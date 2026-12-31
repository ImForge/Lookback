//! The settings file.
//!
//! It is created with explanations and safe defaults the first time Lookback
//! runs. `default.toml` holds that text, and is also where the defaults come
//! from, so the two can never disagree.

mod keys;

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use directories::UserDirs;
use serde::{Deserialize, Serialize};
use toml_edit::DocumentMut;

const DEFAULT: &str = include_str!("default.toml");

pub use keys::talk_key;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read or create {path}: {source}")]
    Io { path: PathBuf, source: io::Error },

    #[error("could not write {path}: {source}")]
    Save { path: PathBuf, source: io::Error },

    #[error("{0}")]
    NotAllowed(String),

    #[error("there is a mistake in {path}:\n{message}")]
    Invalid { path: PathBuf, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub storage: Storage,
    pub capture: Capture,
    pub clip: Clip,
    pub session: Session,
    pub audio: Audio,
    pub notifications: Notifications,
    pub games: Games,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct General {
    pub start_with_windows: bool,
    pub look_for_updates: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    /// Empty means the default, see [`Config::clips_folder`].
    pub folder: PathBuf,
    pub max_storage_gb: f64,
    pub overwrite_oldest: bool,
    pub min_free_disk_gb: f64,
    pub warn_at_percent: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    /// Zero for games, or the number of a screen.
    pub screen: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub max_height: u32,
    pub max_memory_mb: u32,
    pub cursor: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub lengths: Vec<Length>,
    pub seconds_after: u64,
}

/// A clip length and the keys that save it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Length {
    pub seconds: u64,
    pub hotkey: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    /// Empty if there is none.
    pub hotkey: String,
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Audio {
    pub pc_sound: bool,
    pub microphone: bool,
    /// Empty for the one that Windows uses.
    pub microphone_name: String,
    pub microphone_volume: u32,
    /// Empty if there is none.
    pub microphone_hotkey: String,
    pub push_to_talk: bool,
    /// Names that [`talk_key`] knows.
    pub talk_keys: Vec<String>,
    /// Record what is said in the game and in voice chat on two tracks. This
    /// takes the place of `push_to_talk`.
    pub split_microphone: bool,
    pub split_record: Record,
    pub game_talk: Talk,
    pub chat_talk: Talk,
    /// The keys for `chat_talk`. The game has `talk_keys`.
    pub chat_talk_keys: Vec<String>,
    pub split_overlap: bool,
    pub reduce_noise: bool,
    pub voice_chat: bool,
}

/// When a program hears the microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Talk {
    Always,
    Hold,
    Toggle,
    Mute,
}

/// Which voice to record when it is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Record {
    Both,
    Game,
    Chat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notifications {
    pub show: bool,
    pub sound: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Games {
    pub profiles: Vec<Profile>,
}

/// What is different while one game is recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// The name of the game, as in the list of games.
    pub game: String,
    pub max_height: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub lengths: Vec<Length>,
}

impl Config {
    /// Reads the settings, and fills the file if there is none or it is empty.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let io_error = |source| Error::Io {
            path: path.to_owned(),
            source,
        };
        let text = match fs::read_to_string(path) {
            Ok(text) if !text.trim().is_empty() => text,
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(io_error(error)),
            _ => {
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder).map_err(io_error)?;
                }
                fs::write(path, DEFAULT).map_err(io_error)?;
                DEFAULT.to_owned()
            }
        };
        Self::parse(&text).map_err(|message| Error::Invalid {
            path: path.to_owned(),
            message,
        })
    }

    /// Writes the settings that changed. Explanations and everything else that
    /// is in the file stay as they are.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        self.check().map_err(Error::NotAllowed)?;
        let old = Self::load(path)?;
        let save_error = |source| Error::Save {
            path: path.to_owned(),
            source,
        };
        let text = fs::read_to_string(path).map_err(save_error)?;
        let mut file: DocumentMut = text
            .parse()
            .expect("the file was just read without mistakes");

        let table = |config: &Self| {
            toml_edit::ser::to_document(config).expect("settings always fit in a settings file")
        };
        let (old, new) = (table(&old), table(self));
        for (name, section) in new.iter() {
            let section = section.as_table_like().expect("settings are in sections");
            for (key, value) in section.iter() {
                if old[name][key].to_string() == value.to_string() {
                    continue;
                }
                // Assigning a whole item would drop the comments around it.
                let value = value.as_value().expect("a setting is a value").clone();
                let item = &mut file.entry(name).or_insert(toml_edit::table())[key];
                match item.as_value_mut() {
                    Some(place) => {
                        let decor = place.decor().clone();
                        *place = value;
                        *place.decor_mut() = decor;
                    }
                    None => *item = toml_edit::value(value),
                }
            }
        }

        // Replace the file in one step, so a crash cannot leave half of it.
        let unfinished = path.with_extension("toml.part");
        fs::write(&unfinished, file.to_string()).map_err(save_error)?;
        fs::rename(&unfinished, path).map_err(save_error)
    }

    /// Anything missing from `text` gets its default.
    fn parse(text: &str) -> Result<Self, String> {
        let mut settings: toml::Table = DEFAULT.parse().expect("the default settings are valid");
        let changes: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
        for (name, section) in changes {
            match (settings.get_mut(&name), section) {
                (Some(toml::Value::Table(old)), toml::Value::Table(new)) => old.extend(new),
                (_, section) => {
                    settings.insert(name, section);
                }
            }
        }
        let config: Self = settings
            .try_into()
            .map_err(|error: toml::de::Error| error.to_string())?;
        config.check()?;
        Ok(config)
    }

    /// These settings were made from `old`. Returns `new` with the same changes.
    pub fn on_top_of(&self, old: &Self, new: &Self) -> Self {
        let table =
            |config: &Self| toml::Table::try_from(config).expect("settings always fit in a table");
        let (changed, old, mut result) = (table(self), table(old), table(new));
        for (name, section) in &changed {
            for (key, value) in section.as_table().into_iter().flatten() {
                if old[name].get(key) != Some(value) {
                    result[name][key] = value.clone();
                }
            }
        }
        result.try_into().expect("every value was a setting before")
    }

    /// Adds a profile that starts with the general settings.
    pub fn add_profile(&mut self, game: &str) {
        self.games.profiles.push(Profile {
            game: game.to_owned(),
            max_height: self.capture.max_height,
            fps: self.capture.fps,
            bitrate_mbps: self.capture.bitrate_mbps,
            lengths: self.clip.lengths.clone(),
        });
    }

    /// The settings to use while this game is recorded.
    pub fn for_game(&self, game: &str) -> Self {
        let mut config = self.clone();
        let profiles = &self.games.profiles;
        if let Some(profile) = profiles.iter().find(|p| p.game.eq_ignore_ascii_case(game)) {
            config.capture.max_height = profile.max_height;
            config.capture.fps = profile.fps;
            config.capture.bitrate_mbps = profile.bitrate_mbps;
            config.clip.lengths.clone_from(&profile.lengths);
        }
        config
    }

    /// Says what is wrong if a value is not allowed.
    pub fn check(&self) -> Result<(), String> {
        self.check_values()?;
        let profiles = &self.games.profiles;
        for (i, profile) in profiles.iter().enumerate() {
            let game = &profile.game;
            if profiles[..i]
                .iter()
                .any(|p| p.game.eq_ignore_ascii_case(game))
            {
                return Err(format!("{game} has two sets of settings"));
            }
            self.for_game(game)
                .check_values()
                .map_err(|problem| format!("{game}: {problem}"))?;
        }
        Ok(())
    }

    fn check_values(&self) -> Result<(), String> {
        let lengths = &self.clip.lengths;
        let hotkeys = self.hotkeys();
        let used_twice = |keys: &&&str| {
            let same = |other: &&&str| other.eq_ignore_ascii_case(keys);
            hotkeys.iter().filter(same).count() > 1
        };
        if let Some(keys) = hotkeys.iter().find(used_twice) {
            return Err(format!("{keys} is used twice"));
        }
        let gb = |value: f64| (0.0..=1_000_000.0).contains(&value);
        for (valid, problem) in [
            (
                (20..=16_000).contains(&self.capture.max_memory_mb),
                "max_memory_mb must be from 20 to 16000",
            ),
            (
                (240..=2160).contains(&self.capture.max_height),
                "max_height must be from 240 to 2160",
            ),
            (
                gb(self.storage.max_storage_gb),
                "max_storage_gb must be from 0 to 1000000",
            ),
            (
                gb(self.storage.min_free_disk_gb),
                "min_free_disk_gb must be from 0 to 1000000",
            ),
            (
                self.storage.warn_at_percent <= 100,
                "warn_at_percent must be from 0 to 100",
            ),
            (
                (1..=240).contains(&self.capture.fps),
                "fps must be from 1 to 240",
            ),
            (
                (1..=200).contains(&self.capture.bitrate_mbps),
                "bitrate_mbps must be from 1 to 200",
            ),
            (
                !lengths.is_empty(),
                "there must be at least one clip length",
            ),
            (
                lengths.iter().all(|l| (1..=600).contains(&l.seconds)),
                "seconds must be from 1 to 600",
            ),
            (
                self.clip.seconds_after <= 60,
                "seconds_after must be from 0 to 60",
            ),
            (
                self.audio.microphone_volume <= 400,
                "microphone_volume must be from 0 to 400",
            ),
            (
                !self.audio.push_to_talk || !self.audio.talk_keys.is_empty(),
                "talk_keys must have at least one key",
            ),
            (
                self.audio.talk_keys.iter().all(|k| talk_key(k).is_some()),
                "talk_keys has a key that Lookback does not know",
            ),
            (
                self.audio
                    .chat_talk_keys
                    .iter()
                    .all(|k| talk_key(k).is_some()),
                "chat_talk_keys has a key that Lookback does not know",
            ),
        ] {
            if !valid {
                return Err(problem.to_owned());
            }
        }
        Ok(())
    }

    /// All keys that do something.
    pub fn hotkeys(&self) -> Vec<&str> {
        let lengths = self.clip.lengths.iter().map(|length| &length.hotkey);
        lengths
            .chain([&self.session.hotkey, &self.audio.microphone_hotkey])
            .map(String::as_str)
            .filter(|keys| !keys.is_empty())
            .collect()
    }

    /// The longest clip that can be saved, in seconds.
    pub fn longest_clip(&self) -> u64 {
        self.clip
            .lengths
            .iter()
            .map(|l| l.seconds)
            .max()
            .unwrap_or(0)
    }

    /// How much memory the longest clip needs, in MB.
    pub fn memory_needed_mb(&self) -> u64 {
        // Megabits to megabytes.
        u64::from(self.capture.bitrate_mbps) * self.longest_clip() / 8
    }

    /// The Lookback folder in Videos. `None` if there is no Videos folder.
    pub fn default_clips_folder() -> Option<PathBuf> {
        Some(UserDirs::new()?.video_dir()?.join("Lookback"))
    }

    /// The folder for clips. `None` if none is set and there is no default.
    pub fn clips_folder(&self) -> Option<PathBuf> {
        if self.storage.folder.as_os_str().is_empty() {
            Self::default_clips_folder()
        } else {
            Some(self.storage.folder.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_the_file_and_reads_it_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/config.toml");
        let first = Config::load(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), DEFAULT);
        assert_eq!(Config::load(&path).unwrap(), first);
        // The promise that nothing is deleted unless asked.
        assert!(!first.storage.overwrite_oldest);
    }

    #[test]
    fn an_empty_file_is_filled() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        fs::write(&path, " \n").unwrap();
        Config::load(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), DEFAULT);
    }

    #[test]
    fn missing_settings_keep_their_defaults() {
        let defaults = Config::parse("").unwrap();
        let config = Config::parse("[capture]\nfps = 30").unwrap();
        assert_eq!(config.capture.fps, 30);
        assert_eq!(config.capture.bitrate_mbps, defaults.capture.bitrate_mbps);
        assert_eq!(config.clip, defaults.clip);
        assert_eq!(defaults.clip.lengths[0].hotkey, "Ctrl+Shift+F10");
    }

    #[test]
    fn saving_changes_only_what_changed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        let text = "# mine\n[capture]\nfps = 30 # smooth enough\n";
        fs::write(&path, text).unwrap();

        let mut config = Config::load(&path).unwrap();
        config.save(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), text);

        config.capture.fps = 90;
        config.storage.max_storage_gb = 12.5;
        config.storage.folder = r"D:\My clips".into();
        config.clip.lengths.push(Length {
            seconds: 120,
            hotkey: "Alt+F9".to_owned(),
        });
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
        let text = fs::read_to_string(&path).unwrap();
        println!("{text}");
        assert!(text.starts_with("# mine\n[capture]\nfps = 90 # smooth enough\n"));
        assert!(!text.contains("cursor"), "unchanged defaults stay out");
    }

    #[test]
    fn the_default_file_can_be_changed_and_keeps_its_explanations() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        let mut config = Config::load(&path).unwrap();
        config.clip.lengths[0].seconds = 45;
        config.notifications.sound = false;
        config.audio.chat_talk = Talk::Mute;
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
        let comments = |text: &str| text.lines().filter(|l| l.starts_with('#')).count();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(comments(&text), comments(DEFAULT));
    }

    #[test]
    fn a_game_can_have_its_own_settings() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        let mut config = Config::load(&path).unwrap();
        config.add_profile("Hades");
        config.games.profiles[0].fps = 120;
        config.games.profiles[0].lengths[0].seconds = 90;
        config.save(&path).unwrap();
        let config = Config::load(&path).unwrap();
        let hades = config.for_game("hades");
        assert_eq!((hades.capture.fps, hades.longest_clip()), (120, 90));
        assert_eq!(config.for_game("Celeste"), config);

        let mut wrong = config.clone();
        wrong.games.profiles[0].fps = 0;
        assert!(wrong.check().unwrap_err().starts_with("Hades: fps"));
        let mut twice = config;
        twice.add_profile("HADES");
        assert!(twice.check().unwrap_err().contains("two sets"));
    }

    #[test]
    fn mistakes_are_never_saved() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.toml");
        let mut config = Config::load(&path).unwrap();
        config.clip.lengths.clear();
        assert!(matches!(config.save(&path), Err(Error::NotAllowed(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), DEFAULT);
    }

    #[test]
    fn points_out_mistakes() {
        let twice =
            "[clip]\nlengths = [{ seconds = 5, hotkey = 'F9' }, { seconds = 9, hotkey = 'f9' }]";
        for (text, expected) in [
            ("[clip]\nlength = 60", "length"),
            ("[clip]\nlengths = []", "at least one"),
            (
                "[clip]\nlengths = [{ seconds = 0, hotkey = 'F9' }]",
                "seconds must be",
            ),
            (twice, "used twice"),
            (
                "[audio]\nmicrophone_hotkey = 'ctrl+shift+F10'",
                "used twice",
            ),
            ("[capture]\nfps = \"fast\"", "fps"),
            ("[audio]\nchat_talk = 'shout'", "shout"),
            ("[audio]\nchat_talk_keys = ['shout']", "chat_talk_keys has"),
            ("[clips]\nseconds = 60", "clips"),
            ("[storage]\nmax_storage_gb = nan", "max_storage_gb must be"),
            ("clip = 5", "clip"),
            ("[clip", "TOML"),
        ] {
            let message = Config::parse(text).unwrap_err();
            assert!(message.contains(expected), "{text:?} gave {message:?}");
        }
    }
}
