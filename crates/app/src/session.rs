//! What recording one window and watching for games have in common.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use lookback_capture::WindowInfo;
use lookback_config::Config;
use lookback_recorder::{Recorder, Settings};
use lookback_storage::{Details, Library};
use windows::Win32::{
    System::SystemInformation::GetLocalTime,
    UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
        PeekMessageW, QS_ALLINPUT,
    },
};

/// The longest that [`Hotkey::wait`] takes.
const WAIT_MS: u32 = 500;

pub fn start(window: &WindowInfo, config: &Config) -> lookback_recorder::Result<Recorder> {
    Recorder::start(
        window,
        Settings {
            length: Duration::from_secs(config.clip.seconds),
            fps: config.capture.fps,
            bits_per_second: config.capture.bitrate_mbps * 1_000_000,
            cursor: config.capture.cursor,
            pc_sound: config.audio.pc_sound,
            microphone: config.audio.microphone,
        },
    )
}

/// Saves a clip and tells the person how it went. A failed save must not end
/// the recording, so nothing is returned.
pub fn save_clip(recorder: &Recorder, library: &Library, title: &str) {
    if let Err(error) = try_save_clip(recorder, library, title) {
        eprintln!("The clip was not saved: {error}");
    }
}

fn try_save_clip(recorder: &Recorder, library: &Library, title: &str) -> anyhow::Result<()> {
    let clip = recorder.clip().context("nothing has been recorded yet")?;
    let details = Details {
        title: title.to_owned(),
        saved_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
        length_seconds: clip.length().as_secs_f32(),
        favorite: false,
    };
    let (saved, warn) = library.save(&local_time(), details, clip.max_bytes(), |path| {
        clip.write(path)
    })?;
    println!(
        "Saved {:.1} seconds ({} MB) to {}",
        clip.length().as_secs_f32(),
        saved.bytes.div_ceil(1_000_000),
        saved.path.display()
    );
    if warn {
        println!(
            "Over {}% of your clip storage is now used.",
            library.rules().warn_at_percent
        );
    }
    Ok(())
}

/// The keys that save a clip. They work while a game has the keyboard.
pub struct Hotkey {
    // Windows gives the keys back when this is dropped.
    _manager: GlobalHotKeyManager,
}

impl Hotkey {
    pub fn register(keys: &str) -> anyhow::Result<Self> {
        let hotkey: HotKey = keys
            .parse()
            .with_context(|| format!("\"{keys}\" is not a valid hotkey"))?;
        let manager = GlobalHotKeyManager::new()?;
        manager.register(hotkey).with_context(|| {
            format!("could not use {keys}; another program may have it, so choose another hotkey")
        })?;
        Ok(Self { _manager: manager })
    }

    /// Waits a moment. Returns true if the keys were pressed.
    pub fn wait(&self) -> bool {
        // Hotkeys arrive as window messages, which Windows only delivers to a
        // thread that asks for them.
        // SAFETY: `message` is a valid place for Windows to write to.
        unsafe {
            MsgWaitForMultipleObjectsEx(None, WAIT_MS, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        // Take all events, so that none are left for the next call.
        GlobalHotKeyEvent::receiver()
            .try_iter()
            .filter(|event| event.state == HotKeyState::Pressed)
            .count()
            > 0
    }
}

/// Such as `2027-01-31 18-05-09`. File names cannot contain colons.
fn local_time() -> String {
    // SAFETY: this call has no requirements.
    let now = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}
