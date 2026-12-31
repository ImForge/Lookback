//! Opens the settings window.
//!
//! The window runs as a program of its own: Lookback starts itself a second
//! time with the `settings` command. Drawing a window needs far more memory
//! than recording does, and this way all of it is given back on closing. The
//! two talk through the settings file.

use std::process::{Child, Command};

use anyhow::{Context, bail};
use lookback_capture::find_window;
use lookback_config::Config;
use lookback_ui::Settings;
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::SetForegroundWindow};

use crate::{autostart, files::Files, library, tray::PICTURE_SIZE};

/// The settings window, from the side of the tray icon.
#[derive(Default)]
pub struct Window {
    program: Option<Child>,
}

impl Window {
    /// Opens the window, or brings it to the front.
    pub fn open(&mut self, files: &Files) -> anyhow::Result<()> {
        if let Some(program) = &mut self.program
            && program.try_wait()?.is_none()
        {
            if let Ok(window) = find_window(lookback_ui::TITLE) {
                // SAFETY: Windows accepts any handle here.
                let _ = unsafe { SetForegroundWindow(HWND(window.handle as *mut _)) };
            }
            return Ok(());
        }
        let program = Command::new(std::env::current_exe()?)
            .arg("--config")
            .arg(&files.config)
            .arg("settings")
            .spawn()?;
        self.program = Some(program);
        Ok(())
    }
}

/// Shows the window until it is closed.
pub fn show(files: &Files) -> anyhow::Result<()> {
    let config = files.load_config()?;
    let used = library::usage(&config).map_or(0, |usage| usage.bytes);
    let default_folder = Config::default_clips_folder().unwrap_or_default();
    let path = files.config.clone();
    let settings = Settings::new(
        config,
        autostart::is_on(),
        default_folder,
        used,
        move |config, start_with_windows| {
            let save = || {
                let folder = &config.storage.folder;
                if !folder.as_os_str().is_empty() && !folder.is_absolute() {
                    bail!("The folder must be a full path, such as D:\\Clips");
                }
                library::open(config)?;
                config.save(&path)?;
                autostart::set(start_with_windows).context("could not change the start of Windows")
            };
            save().map_err(|error| format!("{error:#}"))
        },
    );
    lookback_ui::show(settings, crate::tray::window_picture(), PICTURE_SIZE)
        .map_err(anyhow::Error::msg)
}
