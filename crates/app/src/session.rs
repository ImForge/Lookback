//! What recording one window and watching for games have in common.

use std::{
    fs::File,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, bail};
use lookback_capture::{Screen, Target, list_screens};
use lookback_config::{self as config, Config, talk_key};
use lookback_recorder::{Record, Recorder, Settings, Talk, Voice};
use lookback_storage::{Clip, Details, LongClip};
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
            microphone_name: config.audio.microphone_name.clone(),
            voice: voice(config),
            reduce_noise: config.audio.reduce_noise,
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
    pub fn new() -> Self {
        Self { on: true }
    }

    /// Returns whether it is now on, if that changed.
    pub fn follow(&mut self, down: bool) -> Option<bool> {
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

/// When the microphone is recorded, and on which tracks.
pub fn voice(config: &Config) -> Voice {
    let audio = &config.audio;
    let talk = |how, names: &[String]| {
        let keys = names.iter().filter_map(|name| talk_key(name)).collect();
        match how {
            config::Talk::Always => Talk::Always,
            config::Talk::Hold => Talk::Hold(keys),
            config::Talk::Toggle => Talk::Toggle(keys),
            config::Talk::Mute => Talk::Mute(keys),
        }
    };
    if audio.split_microphone {
        Voice::Apart {
            game: talk(audio.game_talk, &audio.talk_keys),
            chat: talk(audio.chat_talk, &audio.chat_talk_keys),
            record: match audio.split_record {
                config::Record::Both => Record::Both,
                config::Record::Game => Record::Game,
                config::Record::Chat => Record::Chat,
            },
            overlap: audio.split_overlap,
        }
    } else if audio.push_to_talk {
        Voice::Together(talk(config::Talk::Hold, &audio.talk_keys))
    } else {
        Voice::Together(Talk::Always)
    }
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
    let details = details(title, seconds)?;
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

fn details(title: &str, length_seconds: f32) -> anyhow::Result<Details> {
    Ok(Details {
        title: title.to_owned(),
        saved_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
        length_seconds,
        favorite: false,
    })
}

/// Starts to write everything to the disk. `None` if nothing is recorded yet,
/// which is so for the first moment of a recording.
pub fn start_session(
    recorder: &mut Recorder,
    config: &Config,
    title: &str,
) -> anyhow::Result<Option<LongClip>> {
    if recorder.clip(Duration::ZERO).is_none() {
        return Ok(None);
    }
    let library = library::open(config)?;
    let long = library.start_long(&format!("{} session", local_time()), details(title, 0.0)?)?;
    if let Err(error) = recorder.start_session(&long.unfinished(), long.max_bytes) {
        library.drop_long(&long);
        return Err(error.into());
    }
    tracing::info!(path = %long.unfinished().display(), "writing a session");
    Ok(Some(long))
}

/// Completes the file of a session. The text says why it ended, if the person
/// did not ask for it.
pub fn stop_session(
    recorder: &mut Recorder,
    config: &Config,
    long: LongClip,
) -> anyhow::Result<(Clip, Option<&'static str>)> {
    let library = library::open(config)?;
    let end = recorder.stop_session().context("there is no session")?;
    let end = match end {
        Ok(end) => end,
        Err(error) => {
            // What was written until then may still be good.
            let Some(length) = repair(&long.unfinished()) else {
                library.drop_long(&long);
                return Err(error.into());
            };
            let (clip, _) = library.finish_long(long, length)?;
            return Ok((clip, Some("Writing to the disk failed after that.")));
        }
    };
    let (clip, warn) = library.finish_long(long, end.length.as_secs_f32())?;
    tracing::info!(path = %clip.path.display(), bytes = clip.bytes, ?end, "saved a session");
    let why = if end.full {
        Some("It stopped because the space for clips is full.")
    } else if warn {
        Some("The space for clips is nearly full.")
    } else {
        None
    };
    Ok((clip, why))
}

/// Saves sessions that a crash or a power cut left behind.
pub fn recover_sessions(config: &Config) -> anyhow::Result<Vec<Clip>> {
    Ok(library::open(config)?.recover_long(repair)?)
}

/// Makes the file of a session complete, and returns its length in seconds.
fn repair(path: &Path) -> Option<f32> {
    // This fails if another copy of Lookback still writes to it.
    let repaired = File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(lookback_mux::Error::from)
        .and_then(|file| lookback_mux::recover(&file));
    repaired
        .inspect_err(|error| tracing::warn!(path = %path.display(), %error, "not repaired"))
        .ok()
        .map(|length| length.as_secs_f32())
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
        let mut microphone = Microphone::new();
        assert_eq!(microphone.volume(&config), 150);
        assert_eq!(microphone.follow(true), Some(false));
        assert_eq!(microphone.follow(false), None);
        assert_eq!(microphone.volume(&config), 0);

        assert_eq!(voice(&config), Voice::Together(Talk::Always));
        config.audio.push_to_talk = true;
        assert_eq!(voice(&config), Voice::Together(Talk::Hold(vec![0x56])));
        config.audio.split_microphone = true;
        config.audio.talk_keys = vec!["Mouse button 4".into(), "Mouse button 5".into()];
        let split = Voice::Apart {
            game: Talk::Hold(vec![0x05, 0x06]),
            chat: Talk::Always,
            record: Record::Both,
            overlap: false,
        };
        assert_eq!(voice(&config), split);
    }
}
