//! Opens the window with clips and settings.
//!
//! The window runs as a program of its own: Lookback starts itself a second
//! time with the `window` command. Drawing a window needs far more memory than
//! recording does, and this way all of it is given back on closing. The two
//! talk through small files.

use std::{
    cell::RefCell,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, channel},
    },
    thread,
    time::Duration,
};

use anyhow::bail;
use lookback_audio::{Capture, Source};
use lookback_capture::list_screens;
use lookback_cloud::Error as CloudError;
use lookback_config::{Cloud, Config};
use lookback_detect::{Games, open_programs};
use lookback_mux::Starts;
use lookback_storage::Library;
use lookback_ui::{
    CloudState, FindUpdate, Picture, Program, Shrink, Status, System, TITLE, Uploads, Window,
};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::{
                FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
                SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteW,
            },
            WindowsAndMessaging::{
                FindWindowExW, GetWindowThreadProcessId, IsIconic, SW_RESTORE, SW_SHOWNORMAL,
                SetForegroundWindow, ShowWindow,
            },
        },
    },
    core::{HSTRING, PCWSTR},
};

use crate::{
    account::{self, KeyFile},
    cli,
    files::{Files, Kind},
    frame, library,
    session::screen_name,
    thumbnail, tray, update,
};

/// Opens the window, or brings it to the front.
pub fn open(files: &Files) -> anyhow::Result<()> {
    if let Some(window) = find(files) {
        // SAFETY: Windows accepts any window handle.
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
        return Ok(());
    }
    start_again(files, "window")
}

/// Finds the open window for these settings. Copies of Lookback with other
/// settings have windows with the same title.
fn find(files: &Files) -> Option<HWND> {
    let process: u32 = fs::read_to_string(&files.window).ok()?.parse().ok()?;
    let title = HSTRING::from(TITLE);
    let mut last = None;
    loop {
        // SAFETY: the title is valid text, and Windows checks the handles.
        unsafe {
            let window = FindWindowExW(None, last, None, &title).ok()?;
            let mut owner = 0;
            GetWindowThreadProcessId(window, Some(&mut owner));
            if owner == process {
                return Some(window);
            }
            last = Some(window);
        }
    }
}

/// Starts another copy of this program with the same settings file.
fn start_again(files: &Files, argument: &str) -> anyhow::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    if files.kind == Kind::Chosen {
        command.arg("--config").arg(&files.config);
    }
    command.arg(argument).spawn()?;
    Ok(())
}

/// Shows the window until it is closed.
pub fn show(files: &Files) -> anyhow::Result<()> {
    let config = files.load_config()?;
    if let Err(error) = fs::write(&files.window, std::process::id().to_string()) {
        tracing::warn!(%error, "another start may open a second window");
    }
    let window = Window::new(
        config,
        Outside {
            files: files.clone(),
            listening: RefCell::default(),
        },
    );
    lookback_ui::show(window, tray::window_picture()).map_err(anyhow::Error::msg)
}

/// Remembers what is being recorded, for the window to show.
pub fn write_status(files: &Files, game: Option<&str>) -> std::io::Result<()> {
    fs::write(&files.status, game.unwrap_or_default())
}

struct Outside {
    files: Files,
    /// A microphone that the person tries, and its name.
    listening: RefCell<Option<(String, Capture)>>,
}

fn text<T>(result: anyhow::Result<T>) -> Result<T, String> {
    result.map_err(|error| format!("{error:#}"))
}

impl System for Outside {
    fn library(&self, config: &Config) -> Result<Library, String> {
        text(library::open(config))
    }

    fn load_settings(&self) -> Result<Config, String> {
        text(self.files.load_config())
    }

    fn save_settings(&self, config: &Config) -> Result<(), String> {
        let save = || {
            let folder = &config.storage.folder;
            if !folder.as_os_str().is_empty() && !folder.is_absolute() {
                bail!("The folder must be a full path, such as D:\\Clips");
            }
            library::open(config)?;
            Ok(config.save(&self.files.config)?)
        };
        text(save())
    }

    fn status(&self) -> Status {
        if !cli::is_running(&self.files) {
            return Status::NotRunning;
        }
        match fs::read_to_string(&self.files.status) {
            Ok(game) if !game.is_empty() => Status::Recording(game),
            _ => Status::Waiting,
        }
    }

    fn start(&self) -> Result<(), String> {
        text(start_again(&self.files, cli::BACKGROUND))
    }

    fn open(&self, path: &Path) -> Result<(), String> {
        text(open_path(path))
    }

    fn show_in_folder(&self, file: &Path) -> Result<(), String> {
        // Explorer wants quotes in a place where Rust would not put them. File
        // names cannot contain quotes themselves.
        let argument = format!("/select,\"{}\"", file.display());
        let started = Command::new("explorer.exe").raw_arg(argument).spawn();
        started.map(|_| ()).map_err(|error| error.to_string())
    }

    fn move_to_recycle_bin(&self, files: &[PathBuf]) -> Result<(), String> {
        text(recycle(files))
    }

    fn choose_folder(&self) -> Option<PathBuf> {
        rfd::FileDialog::new().pick_folder()
    }

    fn thumbnailer(&self) -> fn(&Path) -> Option<Picture> {
        thumbnail::make
    }

    fn frame_maker(&self) -> fn(&Path, Duration) -> Option<Picture> {
        frame::make
    }

    fn shrinker(&self) -> Shrink {
        shrink
    }

    fn screens(&self) -> Vec<String> {
        let screens = list_screens().unwrap_or_default();
        let names = screens.iter().enumerate();
        names.map(|(i, screen)| screen_name(i, screen)).collect()
    }

    fn microphones(&self) -> Vec<String> {
        lookback_audio::microphones().unwrap_or_default()
    }

    fn listen(&self, microphone: &str) -> Result<f32, String> {
        let mut listening = self.listening.borrow_mut();
        let capture = match listening.take() {
            Some((name, capture)) if name == microphone && !capture.is_outdated() => capture,
            _ => Capture::start(Source::Microphone(microphone.to_owned()))
                .map_err(|error| error.message())?,
        };
        let (_, capture) = listening.insert((microphone.to_owned(), capture));
        let mut loudest = 0;
        let read = capture.read(|_, samples| {
            let peak = samples.iter().map(|sample| sample.unsigned_abs()).max();
            loudest = loudest.max(peak.unwrap_or_default());
        });
        if let Err(error) = read {
            *listening = None;
            return Err(error.message());
        }
        Ok(f32::from(loudest) / f32::from(i16::MAX))
    }

    fn stop_listening(&self) {
        *self.listening.borrow_mut() = None;
    }

    fn open_programs(&self) -> Vec<Program> {
        let Ok(games) = Games::load(&self.files.games) else {
            return Vec::new();
        };
        let programs = open_programs(&games).unwrap_or_default().into_iter();
        // The part of Lookback next to the clock is another process.
        let programs = programs.filter(|(title, _)| title != TITLE);
        programs
            .map(|(title, exe)| Program { title, exe })
            .collect()
    }

    fn game_names(&self) -> Vec<String> {
        Games::load(&self.files.games)
            .map(|games| games.names())
            .unwrap_or_default()
    }

    fn add_game(&self, name: &str, exe: &str) -> Result<(), String> {
        Games::add(&self.files.games, name, exe).map_err(|error| error.to_string())
    }

    fn can_start_with_windows(&self) -> bool {
        self.files.kind == Kind::Normal
    }

    fn update_finder(&self) -> FindUpdate {
        || text(update::newer_version())
    }

    fn open_download_page(&self) -> Result<(), String> {
        text(open_address(&HSTRING::from(update::DOWNLOAD_PAGE)))
    }

    fn cloud(&self, cloud: Cloud) -> CloudState {
        if account::service(cloud).is_none() {
            CloudState::Missing
        } else if account::is_signed_in(&self.files, cloud) {
            CloudState::SignedIn
        } else {
            CloudState::SignedOut
        }
    }

    fn sign_in(&self, cloud: Cloud, go_on: Arc<AtomicBool>) -> Receiver<Result<(), String>> {
        let (send, done) = channel();
        let key_file = KeyFile(self.files.key(cloud));
        thread::spawn(move || {
            let service = account::service(cloud).ok_or("This copy cannot do that.".to_owned());
            let result = service.and_then(|service| {
                let open = |page: &str| text(open_address(&HSTRING::from(page)));
                let go_on = || go_on.load(Ordering::Relaxed);
                let key = lookback_cloud::sign_in(&service, open, go_on).map_err(|e| match e {
                    CloudError::Stopped => "You did not sign in.".to_owned(),
                    CloudError::SignInNeeded => {
                        format!("{} did not accept the sign-in. Try again.", cloud.name())
                    }
                    CloudError::Unreachable(why) => {
                        format!("{} cannot be reached. {why}", cloud.name())
                    }
                    error => error.to_string(),
                })?;
                text(key_file.save(&key))
            });
            // Nobody listens anymore once the window is closed.
            let _ = send.send(result);
        });
        done
    }

    fn sign_out(&self, cloud: Cloud) -> Result<(), String> {
        fs::remove_file(self.files.key(cloud)).map_err(|error| error.to_string())
    }

    fn open_cloud(&self, cloud: Cloud) -> Result<(), String> {
        // There is no folder before the first clip.
        let folder = fs::read_to_string(self.files.cloud_folder(cloud)).ok();
        let page = folder.filter(|page| page.starts_with("https://"));
        let page = page.unwrap_or_else(|| {
            match cloud {
                Cloud::GoogleDrive => "https://drive.google.com",
                Cloud::OneDrive => "https://onedrive.live.com",
            }
            .to_owned()
        });
        text(open_address(&HSTRING::from(page)))
    }

    fn uploads(&self) -> Uploads {
        let status = fs::read(self.files.uploads()).unwrap_or_default();
        let status: serde_json::Value = serde_json::from_slice(&status).unwrap_or_default();
        let clip = status["clip"].as_str().map(PathBuf::from);
        // An old file says nothing if nobody uploads now.
        if !cli::is_running(&self.files) {
            return Uploads::default();
        }
        Uploads {
            clip: clip.map(|clip| (clip, status["part"].as_f64().unwrap_or(0.0) as f32)),
            text: status["text"].as_str().unwrap_or_default().to_owned(),
        }
    }

    fn games_file(&self) -> PathBuf {
        self.files.games.clone()
    }

    fn logs_folder(&self) -> PathBuf {
        self.files.logs.clone()
    }
}

fn shrink(
    clip: &Path,
    copy: &Path,
    max_bytes: u64,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(), String> {
    let sound = fs::File::open(clip)
        .ok()
        .and_then(|file| Starts::read(file).ok())
        .map_or_else(
            || vec![0],
            |about| {
                let names: Vec<&str> = about.sound.iter().map(String::as_str).collect();
                tracks_to_share(&names)
            },
        );
    lookback_encode::shrink(clip, &sound, copy, max_bytes, progress)
        .map_err(|error| error.to_string())
}

/// The sound tracks that together have everything once. The others hold parts
/// of it a second time.
fn tracks_to_share(names: &[&str]) -> Vec<usize> {
    let find = |wanted| names.iter().position(|name| *name == wanted);
    if let Some(everything) = find(lookback_recorder::EVERYTHING) {
        return vec![everything];
    }
    // Clips from before there was such a track.
    [find("PC sound"), find("Microphone")]
        .into_iter()
        .flatten()
        .collect()
}

/// Opens a file or folder in the program that Windows uses for it.
pub fn open_path(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        bail!("{} does not exist", path.display());
    }
    let address = HSTRING::from(path);
    match shell_open(&address) {
        // For files like games.toml, Windows may not know a program.
        NO_PROGRAM if path.is_file() => {
            Command::new("notepad.exe").arg(path).spawn()?;
            Ok(())
        }
        code => opened(&address, code),
    }
}

/// Opens a web page in the browser.
fn open_address(address: &HSTRING) -> anyhow::Result<()> {
    opened(address, shell_open(address))
}

const NO_PROGRAM: usize = 31;

fn shell_open(address: &HSTRING) -> usize {
    // SAFETY: the address is valid text, and the rest may be empty.
    unsafe { ShellExecuteW(None, None, address, None, None, SW_SHOWNORMAL) }.0 as usize
}

fn opened(address: &HSTRING, code: usize) -> anyhow::Result<()> {
    // Windows promises more than 32 when it worked.
    if code <= 32 {
        bail!(
            "Windows could not open {} (error {code})",
            address.to_string_lossy()
        );
    }
    Ok(())
}

fn recycle(files: &[PathBuf]) -> anyhow::Result<()> {
    // Windows wants one text with a zero after each path, and one at the end.
    let mut paths: Vec<u16> = Vec::new();
    for file in files {
        let file = std::path::absolute(file)?;
        paths.extend(HSTRING::from(file.as_path()).iter());
        paths.push(0);
    }
    paths.push(0);
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(paths.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    // SAFETY: `paths` is a valid list and lives until the call is done.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 || operation.fAnyOperationsAborted.as_bool() {
        bail!("Windows could not delete the clip (error {code}). Is it open in another program?");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_every_sound_once() {
        let new = ["Everything", "PC sound", "Microphone", "Voice chat"];
        assert_eq!(tracks_to_share(&new), [0]);
        assert_eq!(tracks_to_share(&["PC sound", "Microphone"]), [0, 1]);
        assert_eq!(tracks_to_share(&["PC sound", "Without voice chat"]), [0]);
    }

    #[test]
    fn deletes_exactly_the_files_that_were_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for name in ["a b.mp4", "a b.json", "a.mp4"] {
            fs::write(path(name), "Lookback test").unwrap();
        }
        recycle(&[path("a b.mp4"), path("a b.json")]).unwrap();
        assert!(!path("a b.mp4").exists());
        assert!(!path("a b.json").exists());
        assert!(path("a.mp4").exists());
    }
}
