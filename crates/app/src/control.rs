//! Lets other programs, such as a Stream Deck or a script, tell the running
//! Lookback what to do: `lookback clip` passes the wish on and shows the answer.
//!
//! They talk through a named pipe, which is like a file that two programs have
//! open at the same time. Windows only lets programs of the same person write to
//! it, and none from other PCs.

use std::{
    fs::File,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::Path,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use windows::{
    Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, LPARAM, WPARAM},
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
        },
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_WAIT,
        },
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL},
    },
    core::HSTRING,
};

use crate::files::Files;

/// How long to wait for the running Lookback.
const PATIENCE: Duration = Duration::from_secs(5);
/// No wish and no answer is longer.
const LONGEST: u64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    /// Save the last seconds, or the usual number of them.
    Clip(Option<u64>),
    /// Start or stop a session.
    Session,
    Status,
}

impl Wish {
    fn to_text(self) -> String {
        match self {
            Self::Clip(None) => "clip".to_owned(),
            Self::Clip(Some(seconds)) => format!("clip {seconds}"),
            Self::Session => "session".to_owned(),
            Self::Status => "status".to_owned(),
        }
    }

    fn from_text(text: &str) -> Option<Self> {
        match text.split_once(' ').unwrap_or((text, "")) {
            ("clip", "") => Some(Self::Clip(None)),
            ("clip", seconds) => seconds.parse().ok().map(|s| Self::Clip(Some(s))),
            ("session", "") => Some(Self::Session),
            ("status", "") => Some(Self::Status),
            _ => None,
        }
    }
}

/// What was done, or why not.
pub type Answer = Result<String, String>;

/// A wish, and where the answer goes.
pub struct Asked {
    pub wish: Wish,
    pub answer: Sender<Answer>,
}

/// Starts to listen for wishes, and wakes the thread that calls this whenever
/// there is one. This goes on until Lookback ends.
pub fn listen(files: &Files) -> anyhow::Result<Receiver<Asked>> {
    let name = pipe_name(&files.config);
    // Fails if another program pretends to be Lookback.
    let mut pipe = create(&name, true)?;
    let (send, wishes) = channel();
    // SAFETY: plain call.
    let listener = unsafe { GetCurrentThreadId() };
    thread::Builder::new()
        .name("control".to_owned())
        .spawn(move || {
            loop {
                if let Err(error) = serve(&pipe, &send, listener) {
                    tracing::warn!("another program could not be answered: {error:#}");
                }
                // Make the next pipe before this one goes, so that there is always one.
                pipe = match create(&name, false) {
                    Ok(pipe) => pipe,
                    Err(error) => {
                        tracing::warn!("other programs cannot control Lookback now: {error:#}");
                        return;
                    }
                };
            }
        })?;
    Ok(wishes)
}

fn create(name: &str, first: bool) -> anyhow::Result<File> {
    let mut mode = PIPE_ACCESS_DUPLEX;
    if first {
        mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: the name is valid text, and nothing else owns the new handle.
    unsafe {
        let pipe = CreateNamedPipeW(
            &HSTRING::from(name),
            mode,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            2,
            LONGEST as u32,
            LONGEST as u32,
            0,
            None,
        );
        if pipe.is_invalid() {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(OwnedHandle::from_raw_handle(pipe.0).into())
    }
}

/// Waits for one program, and answers it.
fn serve(mut pipe: &File, send: &Sender<Asked>, listener: u32) -> anyhow::Result<()> {
    use std::os::windows::io::AsRawHandle;
    let handle = windows::Win32::Foundation::HANDLE(pipe.as_raw_handle());
    // SAFETY: the handle is a pipe that stays open during the call.
    if let Err(error) = unsafe { ConnectNamedPipe(handle, None) }
        // The other program was faster.
        && error.code() != ERROR_PIPE_CONNECTED.to_hresult()
    {
        return Err(error.into());
    }
    let mut line = String::new();
    BufReader::new(pipe.take(LONGEST)).read_line(&mut line)?;
    let answer = match Wish::from_text(line.trim_end()) {
        Some(wish) => {
            let (answer, answers) = channel();
            send.send(Asked { wish, answer })?;
            // The other thread waits for window messages, so send an empty one.
            // SAFETY: Windows checks the number of the thread.
            let _ = unsafe { PostThreadMessageW(listener, WM_NULL, WPARAM(0), LPARAM(0)) };
            answers.recv()?
        }
        None => Err("The running Lookback is another version. Start it again.".to_owned()),
    };
    let line = match answer {
        Ok(text) => format!("ok {text}\n"),
        Err(text) => format!("no {text}\n"),
    };
    pipe.write_all(line.as_bytes())?;
    // Closing the pipe throws away what was not read yet, so wait for that.
    pipe.sync_all()?;
    Ok(())
}

/// Passes a wish on to the running Lookback, and returns its answer.
pub fn ask(files: &Files, wish: Wish) -> anyhow::Result<String> {
    let name = pipe_name(&files.config);
    let started = Instant::now();
    let pipe = loop {
        let mut options = File::options();
        options.read(true).write(true);
        // The other side may see who asks, but not act in their name.
        options.security_qos_flags(SECURITY_IDENTIFICATION.0);
        match options.open(&name) {
            Ok(pipe) => break pipe,
            Err(error) if started.elapsed() > PATIENCE => return Err(error.into()),
            Err(error) if error.kind() == ErrorKind::NotFound && !crate::cli::is_running(files) => {
                bail!("Lookback is not running");
            }
            // It is answering somebody else, or about to listen.
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    };
    (&pipe).write_all(format!("{}\n", wish.to_text()).as_bytes())?;
    let mut line = String::new();
    BufReader::new(pipe.take(LONGEST)).read_line(&mut line)?;
    match line.trim_end().split_once(' ') {
        Some(("ok", text)) => Ok(text.to_owned()),
        Some(("no", text)) => bail!("{text}"),
        _ => Err(anyhow::anyhow!("{line:?}")).context("Lookback gave no answer"),
    }
}

/// Copies with other settings files have pipes of their own.
fn pipe_name(config: &Path) -> String {
    let path = config.to_string_lossy().to_lowercase();
    let mut name = format!(r"\\.\pipe\Lookback {}", path.replace('\\', "/"));
    // Windows allows 256 characters. The end of the path tells most.
    while name.encode_utf16().count() > 250 {
        let start = r"\\.\pipe\Lookback ".len();
        name.remove(start);
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Kind;

    #[test]
    fn wishes_survive_the_way() {
        for wish in [
            Wish::Clip(None),
            Wish::Clip(Some(90)),
            Wish::Session,
            Wish::Status,
        ] {
            assert_eq!(Wish::from_text(&wish.to_text()), Some(wish));
        }
        for wrong in ["", "clip x", "clip -3", "session now", "dance"] {
            assert_eq!(Wish::from_text(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn long_paths_still_give_a_name() {
        let name = pipe_name(Path::new(&format!(r"C:\{}\config.toml", "é".repeat(400))));
        assert!(name.encode_utf16().count() <= 250);
        assert!(name.starts_with(r"\\.\pipe\Lookback é") && name.ends_with("/config.toml"));
    }

    #[test]
    fn a_running_lookback_answers() {
        let folder = tempfile::tempdir().unwrap();
        let files = Files::next_to(&folder.path().join("config.toml"), Kind::Chosen).unwrap();
        assert!(ask(&files, Wish::Status).is_err(), "nobody listens");
        let wishes = listen(&files).unwrap();
        thread::spawn(move || {
            for asked in wishes {
                let answer = match asked.wish {
                    Wish::Clip(Some(seconds)) => Ok(format!("{seconds} é")),
                    _ => Err("not now".to_owned()),
                };
                asked.answer.send(answer).unwrap();
            }
        });
        for seconds in 1..20 {
            let answer = ask(&files, Wish::Clip(Some(seconds))).unwrap();
            assert_eq!(answer, format!("{seconds} é"));
            let refused = ask(&files, Wish::Session).unwrap_err();
            assert_eq!(refused.to_string(), "not now");
        }
    }
}
