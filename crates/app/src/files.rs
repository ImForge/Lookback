//! Where Lookback keeps its own files.

use std::path::{Path, PathBuf};

use anyhow::Context;
use directories::ProjectDirs;
use lookback_config::Config;

#[derive(Clone)]
pub struct Files {
    pub config: PathBuf,
    /// The person's own list of games.
    pub games: PathBuf,
    /// The folder with log files.
    pub logs: PathBuf,
    /// Holds the name of the game that is being recorded.
    pub status: PathBuf,
    /// False if the person chose another settings file.
    pub are_default: bool,
}

impl Files {
    pub fn new() -> anyhow::Result<Self> {
        let folders = ProjectDirs::from("", "", "Lookback")
            .context("Windows did not say where settings are kept")?;
        Ok(Self {
            config: folders.config_dir().join("config.toml"),
            games: folders.config_dir().join("games.toml"),
            // Logs stay on this PC, while settings may follow the person.
            logs: folders.data_local_dir().join("logs"),
            status: folders.data_local_dir().join("recording.txt"),
            are_default: true,
        })
    }

    /// Keeps everything next to another settings file.
    pub fn next_to(config: &Path) -> anyhow::Result<Self> {
        let config = std::path::absolute(config)?;
        Ok(Self {
            games: config.with_file_name("games.toml"),
            logs: config.with_file_name("logs"),
            status: config.with_file_name("recording.txt"),
            are_default: false,
            config,
        })
    }

    pub fn load_config(&self) -> anyhow::Result<Config> {
        Ok(Config::load(&self.config)?)
    }
}
