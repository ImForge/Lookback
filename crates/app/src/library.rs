use std::path::PathBuf;

use anyhow::Context;
use lookback_config::Config;
use lookback_storage::{Library, Rules, size_text};

const GB: f64 = 1e9;

/// Opens the clips folder with the rules from the settings.
pub fn open(config: &Config) -> anyhow::Result<Library> {
    let folder = config
        .clips_folder()
        .context("there is no Videos folder; set one in the settings")?;
    let storage = &config.storage;
    let rules = Rules {
        max_bytes: (storage.max_storage_gb * GB) as u64,
        overwrite_oldest: storage.overwrite_oldest,
        min_free_bytes: (storage.min_free_disk_gb * GB) as u64,
        warn_at_percent: storage.warn_at_percent,
    };
    let shown = folder.display().to_string();
    Library::open(folder, rules).with_context(|| format!("could not open {shown}"))
}

pub fn list(config: &Config) -> anyhow::Result<()> {
    let library = open(config)?;
    let clips = library.clips()?;
    for clip in &clips {
        let note = match &clip.details {
            Some(details) if details.upload_to.is_some() => "waiting to be uploaded",
            Some(details) if details.favorite => "favorite",
            Some(_) => "",
            None => "not made by Lookback",
        };
        println!(
            "{:>7} MB  {}  {note}",
            clip.bytes.div_ceil(1_000_000),
            clip.path.display()
        );
    }
    let used: u64 = clips.iter().map(|clip| clip.bytes).sum();
    println!(
        "{} clips use {} of {}",
        clips.len(),
        size_text(used),
        size_text(library.rules().max_bytes)
    );
    Ok(())
}

/// Marks the newest clip as a favorite or not, and returns where it is.
pub fn favorite(config: &Config, favorite: bool) -> anyhow::Result<PathBuf> {
    let clip = open(config)?
        .set_newest_favorite(favorite)?
        .context("there are no clips yet")?;
    Ok(clip.path)
}

/// What the tray menu and the window show about saved clips.
pub struct Usage {
    pub bytes: u64,
    pub max_bytes: u64,
    pub warn_at_percent: u8,
    /// `None` if Lookback has not made any clips yet.
    pub newest_is_favorite: Option<bool>,
}

pub fn usage(config: &Config) -> anyhow::Result<Usage> {
    let library = open(config)?;
    let clips = library.clips()?;
    Ok(Usage {
        bytes: clips.iter().map(|clip| clip.bytes).sum(),
        max_bytes: library.rules().max_bytes,
        warn_at_percent: library.rules().warn_at_percent,
        newest_is_favorite: clips
            .iter()
            .rev()
            .find_map(|clip| clip.details.as_ref().map(|d| d.favorite)),
    })
}
