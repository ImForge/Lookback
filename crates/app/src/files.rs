//! Where Lookback keeps its own files.

use std::path::{Path, PathBuf};

use anyhow::Context;
use directories::ProjectDirs;
use lookback_config::{Cloud, Config};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Where Windows wants settings to be.
    Normal,
    /// Next to the program, such as on a USB drive.
    Portable,
    /// The person named a settings file.
    Chosen,
}

#[derive(Clone)]
pub struct Files {
    pub config: PathBuf,
    /// The person's own list of games.
    pub games: PathBuf,
    /// The folder with log files.
    pub logs: PathBuf,
    /// Holds the name of the game that is being recorded.
    pub status: PathBuf,
    /// Holds the number of the process that shows the window.
    pub window: PathBuf,
    /// Which settings these are.
    pub kind: Kind,
}

impl Files {
    /// The usual files. A `config.toml` next to the program makes it portable.
    pub fn new() -> anyhow::Result<Self> {
        let portable = std::env::current_exe()?.with_file_name("config.toml");
        if portable.is_file() {
            return Self::next_to(&portable, Kind::Portable);
        }
        let folders = ProjectDirs::from("", "", "Lookback")
            .context("Windows did not say where settings are kept")?;
        Ok(Self {
            config: folders.config_dir().join("config.toml"),
            games: folders.config_dir().join("games.toml"),
            // Logs stay on this PC, while settings may follow the person.
            logs: folders.data_local_dir().join("logs"),
            status: folders.data_local_dir().join("recording.txt"),
            window: folders.data_local_dir().join("window.txt"),
            kind: Kind::Normal,
        })
    }

    /// Keeps everything next to another settings file.
    pub fn next_to(config: &Path, kind: Kind) -> anyhow::Result<Self> {
        let config = std::path::absolute(config)?;
        Ok(Self {
            games: config.with_file_name("games.toml"),
            logs: config.with_file_name("logs"),
            status: config.with_file_name("recording.txt"),
            window: config.with_file_name("window.txt"),
            kind,
            config,
        })
    }

    /// Holds the encrypted key of the person's account at this service.
    pub fn key(&self, cloud: Cloud) -> PathBuf {
        self.status.with_file_name(format!("{}.key", cloud.id()))
    }

    /// Holds the web address of the folder with clips at this service.
    pub fn cloud_folder(&self, cloud: Cloud) -> PathBuf {
        self.status.with_file_name(format!("{}.txt", cloud.id()))
    }

    /// Holds what is being uploaded.
    pub fn uploads(&self) -> PathBuf {
        self.status.with_file_name("uploads.json")
    }

    pub fn load_config(&self) -> anyhow::Result<Config> {
        Ok(Config::load(&self.config)?)
    }
}
