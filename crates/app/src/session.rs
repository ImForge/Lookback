//! What recording one window and watching for games have in common.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

/// Clips that were asked for but still wait for the moments after the keys.
#[derive(Default)]
pub struct Waiting(Vec<(Instant, u64)>);

impl Waiting {
    pub fn add(&mut self, seconds: u64, config: &Config) {
        // Something from before the keys always stays in the clip.
        let after = config.clip.seconds_after.min(seconds.saturating_sub(1));
        let due = Instant::now() + Duration::from_secs(after);
        // Pressing twice does not give two clips of the same moment.
        if after == 0 || self.0.iter().all(|(_, waiting)| *waiting != seconds) {
            self.0.push((due, seconds));
        }
    }

    /// Takes the lengths of the clips to save now: those that waited long
    /// enough, or all of them if no more moments will come.
    pub fn due(&mut self, all: bool) -> Vec<u64> {
        let now = Instant::now();
        let due = self.0.extract_if(.., |(due, _)| all || *due <= now);
        due.map(|(_, seconds)| seconds).collect()
    }
}

/// Follows the keys for the microphone.
pub struct Microphone {
    on: bool,
}

impl Microphone {
    pub fn new(config: &Config) -> Self {
        Self {
            on: !only_while_held(config),
        }
    }

    /// Returns whether it is now on, if that changed in a way that the person
    /// may want to hear about.
    pub fn follow(&mut self, down: bool, config: &Config) -> Option<bool> {
        if only_while_held(config) {
            self.on = down;
            return None;
        }
        if !down {
            return None;
        }
        self.on = !self.on;
        Some(self.on)
    }

    pub fn volume(&self, config: &Config) -> u32 {
        if self.on {
            config.audio.microphone_volume
        } else {
            0
        }
    }
}

/// Without keys to hold, the microphone would always be off.
fn only_while_held(config: &Config) -> bool {
    config.audio.push_to_talk && !config.audio.microphone_hotkey.is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        let folder = tempfile::tempdir().unwrap();
        Config::load(&folder.path().join("config.toml")).unwrap()
    }

    #[test]
    fn clips_wait_for_the_moments_after_the_keys() {
        let mut config = config();
        let mut waiting = Waiting::default();
        waiting.add(30, &config);
        waiting.add(30, &config);
        assert_eq!(waiting.due(false), [30, 30]);

        config.clip.seconds_after = 5;
        waiting.add(30, &config);
        waiting.add(30, &config);
        waiting.add(1, &config);
        assert_eq!(waiting.due(false), [1], "a second has no time to wait");
        assert_eq!(waiting.due(true), [30]);
        assert!(waiting.due(true).is_empty());
    }

    #[test]
    fn the_microphone_follows_its_keys() {
        let mut config = config();
        config.audio.microphone_volume = 150;
        let mut microphone = Microphone::new(&config);
        assert_eq!(microphone.volume(&config), 150);
        assert_eq!(microphone.follow(true, &config), Some(false));
        assert_eq!(microphone.follow(false, &config), None);
        assert_eq!(microphone.volume(&config), 0);

        config.audio.push_to_talk = true;
        let microphone = Microphone::new(&config);
        assert_eq!(microphone.volume(&config), 150, "there are no keys");
        config.audio.microphone_hotkey = "F8".to_owned();
        let mut microphone = Microphone::new(&config);
        assert_eq!(microphone.volume(&config), 0);
        microphone.follow(true, &config);
        assert_eq!(microphone.volume(&config), 150);
        microphone.follow(false, &config);
        assert_eq!(microphone.volume(&config), 0);
    }
}
