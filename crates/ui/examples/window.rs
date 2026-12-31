//! Opens the window with example clips, and changes nothing:
//! `cargo run -p lookback-ui --example window`

use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use lookback_config::Config;
use lookback_storage::{Details, Library, Rules};
use lookback_ui::{Picture, Status, System, Window, show};

struct Example(PathBuf);

impl System for Example {
    fn library(&self, _: &Config) -> Result<Library, String> {
        let rules = Rules {
            max_bytes: 5_000_000_000,
            overwrite_oldest: false,
            min_free_bytes: 0,
            warn_at_percent: 80,
        };
        Library::open(self.0.join("clips"), rules).map_err(|error| error.to_string())
    }
    fn save_settings(&self, _: &Config) -> Result<(), String> {
        Ok(())
    }
    fn status(&self) -> Status {
        Status::Recording("Hades".to_owned())
    }
    fn start(&self) -> Result<(), String> {
        Ok(())
    }
    fn open(&self, _: &Path) -> Result<(), String> {
        Err("This is only an example.".to_owned())
    }
    fn show_in_folder(&self, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn move_to_recycle_bin(&self, _: &[PathBuf]) -> Result<(), String> {
        Ok(())
    }
    fn choose_folder(&self) -> Option<PathBuf> {
        None
    }
    fn thumbnailer(&self) -> fn(&Path) -> Option<Picture> {
        // A gradient in a colour that depends on the name.
        |path| {
            let seed = path.to_string_lossy().bytes().fold(7_u32, |sum, byte| {
                sum.wrapping_mul(31).wrapping_add(u32::from(byte))
            });
            let (width, height) = (320, 180);
            let pixel = |i: usize| {
                let (x, y) = (i % width, i / width);
                let part =
                    |shift: u32, along: usize| ((seed >> shift) as usize % 120 + along / 3) as u8;
                [part(0, x), part(8, y), part(16, x + y), 255]
            };
            Some(Picture {
                width,
                height,
                rgba: (0..width * height).flat_map(pixel).collect(),
            })
        }
    }
    fn games_file(&self) -> PathBuf {
        self.0.join("games.toml")
    }
    fn logs_folder(&self) -> PathBuf {
        self.0.join("logs")
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::temp_dir().join("lookback-example");
    let example = Example(folder.clone());
    let config = Config::load(&folder.join("config.toml"))?;
    let library = example.library(&config)?;
    if library.clips()?.is_empty() && std::env::args().len() < 2 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
        for (i, (title, name)) in [
            ("Hades", "First win against the boss"),
            ("Celeste", "Golden strawberry"),
            ("Hades", "2026-12-31 13-02-11"),
            ("Counter-Strike 2", "Ace on Mirage"),
            (
                "Rocket League",
                "Overtime goal from the other side of the field",
            ),
            ("Counter-Strike 2", "2026-12-30 21-44-02"),
        ]
        .into_iter()
        .enumerate()
        {
            let details = Details {
                title: title.to_owned(),
                saved_at: now - 7_000_000 * i as u64 * i as u64,
                length_seconds: 15.0 * (i + 1) as f32,
                favorite: i % 3 == 0,
            };
            library.save(name, details, 0, |path| fs::write(path, vec![0; 4_000_000]))?;
        }
    }
    let icon = Picture {
        width: 16,
        height: 16,
        rgba: vec![255; 16 * 16 * 4],
    };
    Ok(show(Window::new(config, example), icon)?)
}
