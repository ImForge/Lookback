//! What recording one window and watching for games have in common.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use lookback_capture::{Screen, Target, list_screens};
use lookback_config::Config;
use lookback_recorder::{Recorder, Settings};
use lookback_storage::{Clip, Details};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::library;

pub fn start(target: &Target, config: &Config) -> lookback_recorder::Result<Recorder> {
    Recorder::start(
        target,
        Settings {
            length: Duration::from_secs(config.longest_clip()),
            max_bytes: config.capture.max_memory_mb as usize * 1_000_000,
            fps: config.capture.fps,
            bits_per_second: config.capture.bitrate_mbps * 1_000_000,
            max_height: config.capture.max_height,
            cursor: config.capture.cursor,
            pc_sound: config.audio.pc_sound,
            microphone: config.audio.microphone,
            voice_chat: config.audio.voice_chat,
        },
    )
}

/// Such as `Screen 1 (1920 x 1080)`, where `i` starts at zero.
pub fn screen_name(i: usize, screen: &Screen) -> String {
    format!("Screen {} ({} x {})", i + 1, screen.width, screen.height)
}

/// Finds a screen by its number, which starts at one.
pub fn find_screen(number: usize) -> anyhow::Result<Target> {
    let mut screens = list_screens()?;
    let count = screens.len();
    if !(1..=count).contains(&number) {
        bail!("there is no screen {number}; this PC has {count}");
    }
    Ok(Target::Screen(screens.swap_remove(number - 1)))
}

pub struct Saved {
    pub clip: Clip,
    pub seconds: f32,
    /// Set when this clip took storage past the warning level.
    pub warning: Option<String>,
}

pub fn save_clip(
    recorder: &Recorder,
    config: &Config,
    title: &str,
    seconds: u64,
) -> anyhow::Result<Saved> {
    // Take the clip first. Everything after this may take a moment.
    let clip = recorder
        .clip(Duration::from_secs(seconds))
        .context("nothing has been recorded yet")?;
    let seconds = clip.length().as_secs_f32();
    let details = Details {
        title: title.to_owned(),
        saved_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
        length_seconds: seconds,
        favorite: false,
    };
    let library = library::open(config)?;
    let (saved, warn) = library.save(&local_time(), details, clip.max_bytes(), |path| {
        clip.write(path)
    })?;
    tracing::info!(path = %saved.path.display(), seconds, bytes = saved.bytes, "saved a clip");
    let next = if config.storage.overwrite_oldest {
        "When it is full, your oldest clips are deleted."
    } else {
        "When it is full, new clips are not saved."
    };
    Ok(Saved {
        clip: saved,
        seconds,
        warning: warn.then(|| {
            format!(
                "Over {}% of your clip storage is now used. {next}",
                config.storage.warn_at_percent
            )
        }),
    })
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
