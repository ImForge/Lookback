//! The settings file.
//!
//! It is created with explanations and safe defaults the first time Lookback
//! runs. `default.toml` holds that text, and is also where the defaults come
//! from, so the two can never disagree.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use directories::{ProjectDirs, UserDirs};
use serde::Deserialize;

const DEFAULT: &str = include_str!("default.toml");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Windows did not say where settings are kept")]
    NoHome,

    #[error("could not read or create {path}: {source}")]
    Io { path: PathBuf, source: io::Error },

    #[error("there is a mistake in {path}:\n{message}")]
    Invalid { path: PathBuf, message: String },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub storage: Storage,
    pub capture: Capture,
    pub clip: Clip,
    pub audio: Audio,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    /// Empty means the default, see [`Config::clips_folder`].
    pub folder: PathBuf,
    pub max_storage_gb: f64,
    pub overwrite_oldest: bool,
    pub min_free_disk_gb: f64,
    pub warn_at_percent: u8,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub cursor: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub seconds: u64,
    pub hotkey: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Audio {
    pub pc_sound: bool,
    pub microphone: bool,
}

impl Config {
    /// Where the settings file is.
    pub fn default_path() -> Result<PathBuf, Error> {
        let folders = ProjectDirs::from("", "", "Lookback").ok_or(Error::NoHome)?;
        Ok(folders.config_dir().join("config.toml"))
    }

    /// Where the person's own list of games is.
    pub fn games_path() -> Result<PathBuf, Error> {
        Ok(Self::default_path()?.with_file_name("games.toml"))
    }

    /// Reads the settings, and creates the file if there is none.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let io_error = |source| Error::Io {
            path: path.to_owned(),
            source,
        };
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder).map_err(io_error)?;
                }
                fs::write(path, DEFAULT).map_err(io_error)?;
                DEFAULT.to_owned()
            }
            Err(error) => return Err(io_error(error)),
        };
        Self::parse(&text).map_err(|message| Error::Invalid {
            path: path.to_owned(),
            message,
        })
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

    fn check(&self) -> Result<(), String> {
        let gb = |value: f64| (0.0..=1_000_000.0).contains(&value);
        for (valid, problem) in [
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
                (1..=600).contains(&self.clip.seconds),
                "seconds must be from 1 to 600",
            ),
        ] {
            if !valid {
                return Err(problem.to_owned());
            }
        }
        Ok(())
    }

    /// The folder for clips. `None` if none is set and there is no Videos
    /// folder.
    pub fn clips_folder(&self) -> Option<PathBuf> {
        if self.storage.folder.as_os_str().is_empty() {
            Some(UserDirs::new()?.video_dir()?.join("Lookback"))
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
    fn missing_settings_keep_their_defaults() {
        let config = Config::parse("[clip]\nseconds = 60").unwrap();
        assert_eq!(config.clip.seconds, 60);
        assert_eq!(config.clip.hotkey, "Ctrl+Shift+F10");
        assert_eq!(config.capture, Config::parse("").unwrap().capture);
    }

    #[test]
    fn points_out_mistakes() {
        for (text, expected) in [
            ("[clip]\nsecond = 60", "second"),
            ("[clip]\nseconds = 0", "seconds must be"),
            ("[clip]\nseconds = \"long\"", "seconds"),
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
