use std::{
    io::{self, Read, Seek, SeekFrom},
    thread,
};

use lookback_config::Cloud;
use ureq::http::Method;

use crate::{Account, Error, Result, google, hash::fingerprint, onedrive};

/// How much to send at once. Google wants multiples of 256 KB and Microsoft of
/// 320 KB, except at the end.
const PIECE: u64 = if cfg!(test) { 16 } else { 5 << 20 };

/// How often to try again in a row before giving up for now.
const TRIES: u32 = 5;

/// A complete upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploaded {
    /// The web page with the clip.
    pub link: Option<String>,
    /// The web page with all clips.
    pub folder: String,
}

/// An upload that stopped halfway. Pass it to the next try, to go on there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    address: String,
    bytes: u64,
    hash: String,
}

/// A file at the service.
pub(crate) struct Remote {
    pub id: String,
    pub bytes: Option<u64>,
    pub hash: Option<String>,
    pub link: Option<String>,
}

/// What the service says about an upload.
pub(crate) enum Step {
    /// This many bytes arrived.
    Sent(u64),
    Done(Remote),
    /// It does not know this upload anymore.
    Gone,
    /// Ask how much arrived.
    Unclear,
}

impl Account {
    /// Uploads a file to the folder of a game, and checks that it arrived.
    ///
    /// `progress` hears which part is done, and stops the upload with false.
    pub fn upload(
        &mut self,
        file: &mut (impl Read + Seek),
        game: &str,
        name: &str,
        unfinished: &mut Option<Unfinished>,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<Uploaded> {
        file.rewind().map_err(unreadable)?;
        let (bytes, hash) = fingerprint(self.cloud(), file).map_err(unreadable)?;
        if bytes == 0 {
            return Err(Error::Refused("The clip is empty".to_owned()));
        }
        let (game_folder, folder) = match self.cloud() {
            Cloud::GoogleDrive => self.google_folders(game)?,
            Cloud::OneDrive => (game.to_owned(), self.onedrive_folder()?),
        };
        // Lookback may have ended just after an upload, or never heard that it
        // was complete. Then the clip is there already.
        let there = match self.cloud() {
            Cloud::GoogleDrive => self.google_find(&game_folder, name)?,
            Cloud::OneDrive => self.onedrive_find(&game_folder, name)?,
        };
        let same = |r: &Remote| r.bytes == Some(bytes) && r.hash.as_ref() == Some(&hash);
        if let Some(remote) = there.into_iter().find(same) {
            *unfinished = None;
            return Ok(Uploaded {
                link: remote.link,
                folder,
            });
        }

        let before = unfinished
            .take()
            .filter(|old| old.bytes == bytes && old.hash == hash);
        let (address, step) = match before {
            Some(old) => (old.address, Step::Unclear),
            None => {
                let address = match self.cloud() {
                    Cloud::GoogleDrive => self.google_start(&game_folder, name, bytes)?,
                    Cloud::OneDrive => self.onedrive_start(&game_folder, name)?,
                };
                (address, Step::Sent(0))
            }
        };
        *unfinished = Some(Unfinished {
            address: address.clone(),
            bytes,
            hash: hash.clone(),
        });
        let sent = self.send(file, &address, bytes, step, progress);
        // Only these two can go on later.
        if !matches!(sent, Err(Error::Stopped | Error::Unreachable(_))) {
            *unfinished = None;
        }
        let Some(remote) = sent? else {
            *unfinished = None;
            return Err(Error::Unreachable("the upload has to start again".into()));
        };
        let harmed = remote.hash.as_ref().is_some_and(|there| *there != hash);
        if remote.bytes != Some(bytes) || harmed {
            self.remove(&remote);
            return Err(Error::Unreachable("the clip arrived damaged".into()));
        }
        Ok(Uploaded {
            link: remote.link,
            folder,
        })
    }

    /// Sends the pieces that are missing. `None` if the service forgot the
    /// upload.
    fn send(
        &self,
        file: &mut (impl Read + Seek),
        address: &str,
        bytes: u64,
        mut step: Step,
        progress: &mut dyn FnMut(f32) -> bool,
    ) -> Result<Option<Remote>> {
        let mut arrived = 0;
        // Tries in a row that brought nothing.
        let mut failed = 0;
        loop {
            let sending = matches!(step, Step::Sent(_));
            let asked = match step {
                Step::Done(remote) => return Ok(Some(remote)),
                Step::Gone => return Ok(None),
                Step::Sent(sent) if sent < bytes => {
                    if !progress((sent as f64 / bytes as f64) as f32) {
                        return Err(Error::Stopped);
                    }
                    let mut piece = vec![0; PIECE.min(bytes - sent) as usize];
                    file.seek(SeekFrom::Start(sent))
                        .and_then(|_| file.read_exact(&mut piece))
                        .map_err(unreadable)?;
                    let last = sent + piece.len() as u64 - 1;
                    self.put(address, &format!("bytes {sent}-{last}/{bytes}"), &piece)
                }
                // Also when everything is there, but without a word about the
                // file yet.
                Step::Sent(_) | Step::Unclear => self.ask_progress(address, bytes),
            };
            let problem = match asked {
                Ok(Step::Sent(sent)) => {
                    step = Step::Sent(sent);
                    if sent > arrived {
                        arrived = sent;
                        failed = 0;
                        continue;
                    }
                    if !sending {
                        continue;
                    }
                    "it does not take the clip".to_owned()
                }
                Ok(next) => {
                    step = next;
                    if !(sending && matches!(step, Step::Unclear)) {
                        continue;
                    }
                    "it does not take the clip".to_owned()
                }
                Err(Error::Unreachable(why)) => {
                    step = Step::Unclear;
                    why
                }
                Err(error) => return Err(error),
            };
            failed += 1;
            if failed > TRIES {
                return Err(Error::Unreachable(problem));
            }
            tracing::info!("a part of an upload is tried again: {problem}");
            thread::sleep(self.service.wait * 2_u32.pow(failed - 1));
        }
    }

    fn put(&self, address: &str, range: &str, piece: &[u8]) -> Result<Step> {
        // The address itself is the permission. OneDrive refuses more.
        let headers = [("Content-Range", range)];
        self.read(self.http.send(&Method::PUT, address, &headers, piece)?)
    }

    fn ask_progress(&self, address: &str, bytes: u64) -> Result<Step> {
        match self.cloud() {
            Cloud::GoogleDrive => self.put(address, &format!("bytes */{bytes}"), &[]),
            Cloud::OneDrive => self.read(self.http.send(&Method::GET, address, &[], &[])?),
        }
    }

    fn read(&self, answer: crate::http::Answer) -> Result<Step> {
        match self.cloud() {
            // The address has ended. This says nothing about the person's key.
            _ if answer.status == 401 => Ok(Step::Gone),
            Cloud::GoogleDrive => google::read_step(answer),
            Cloud::OneDrive => onedrive::read_step(answer),
        }
    }

    /// Removes a copy that this upload just made.
    fn remove(&mut self, remote: &Remote) {
        if remote.id.is_empty() {
            return;
        }
        let files = &self.service.addresses.files;
        let address = match self.cloud() {
            Cloud::GoogleDrive => format!("{files}/drive/v3/files/{}", remote.id),
            Cloud::OneDrive => format!("{files}/v1.0/me/drive/items/{}", remote.id),
        };
        let removed = self.ask(Method::DELETE, &address, &[], None);
        if let Err(error) = removed.and_then(crate::http::Answer::good) {
            tracing::warn!("a damaged copy stays there: {error}");
        }
    }
}

fn unreadable(error: io::Error) -> Error {
    Error::Refused(format!("The clip could not be read: {error}"))
}
