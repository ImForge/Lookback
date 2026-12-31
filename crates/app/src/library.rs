use anyhow::Context;
use lookback_config::Config;
use lookback_storage::{Library, Rules};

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
        "{} clips use {:.1} of {:.1} GB",
        clips.len(),
        used as f64 / GB,
        library.rules().max_bytes as f64 / GB
    );
    Ok(())
}

pub fn favorite(config: &Config, favorite: bool) -> anyhow::Result<()> {
    let clip = open(config)?
        .set_newest_favorite(favorite)?
        .context("there are no clips yet")?;
    println!(
        "{} is {} a favorite",
        clip.path.display(),
        if favorite { "now" } else { "no longer" }
    );
    Ok(())
}
