//! Writes everything to the disk while it is recorded, next to the last
//! moments that stay in memory.

use std::{
    fs::File,
    io::BufWriter,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    thread::{self, JoinHandle},
    time::Duration,
};

use lookback_buffer::Packet;
use lookback_mux::{SessionFormat, SessionWriter};

use crate::{Error, Result};

/// If the disk is this many packets behind, about 20 seconds, it is too slow.
const MOST_WAITING: usize = 8192;

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionEnd {
    pub length: Duration,
    /// It stopped by itself, because it reached the size that was allowed.
    pub full: bool,
}

pub struct Session(JoinHandle<Result<SessionEnd>>);

/// Hands packets to the thread that writes them. The session ends when this is
/// dropped.
pub struct Feed(SyncSender<(usize, Packet)>);

impl Feed {
    /// Track 0 is the video. Returns false if the session cannot go on.
    pub fn push(&self, track: usize, packet: &Packet) -> bool {
        match self.0.try_send((track, packet.clone())) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                tracing::error!("the disk is too slow, so the session ends here");
                false
            }
            // It has said why already.
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

impl Session {
    /// `first` is the first packet of the video, which must be pushed too.
    pub fn start(
        path: &Path,
        format: SessionFormat,
        first: &Packet,
        max_bytes: u64,
    ) -> Result<(Self, Feed)> {
        // Others may look at the file, but not change it. This also tells
        // another copy of Lookback that it was not left behind by a crash.
        const FILE_SHARE_READ: u32 = 1;
        let file = File::options()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .map_err(lookback_mux::Error::from)?;
        let writer = SessionWriter::new(BufWriter::new(file), format, first)?;
        let (feed, packets) = sync_channel(MOST_WAITING);
        let thread = thread::spawn(move || {
            write(writer, packets, max_bytes)
                .inspect_err(|error| tracing::error!(%error, "the session stopped"))
        });
        Ok((Self(thread), Feed(feed)))
    }

    pub fn is_running(&self) -> bool {
        !self.0.is_finished()
    }

    /// Waits until the file is complete. The [`Feed`] must be gone.
    pub fn join(self) -> Result<SessionEnd> {
        self.0.join().unwrap_or(Err(Error::Crashed))
    }
}

fn write(
    mut writer: SessionWriter<BufWriter<File>>,
    packets: Receiver<(usize, Packet)>,
    max_bytes: u64,
) -> Result<SessionEnd> {
    let mut full = false;
    for (track, packet) in packets {
        match writer.push(track, packet) {
            // As long as one file can be. What is there is still good.
            Err(lookback_mux::Error::TooLarge) => full = true,
            other => other?,
        }
        full |= writer.bytes() > max_bytes;
        if full {
            break;
        }
    }
    Ok(SessionEnd {
        length: writer.finish()?,
        full,
    })
}
