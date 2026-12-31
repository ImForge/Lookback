//! Opens the window with example clips, and changes nothing:
//! `cargo run -p lookback-ui --example window`

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::AtomicBool,
        mpsc::{Receiver, channel},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use lookback_buffer::Packet;
use lookback_config::{Cloud, Config};
use lookback_mux::{Video, write_mp4};
use lookback_storage::{Details, Library, Rules};
use lookback_ui::{
    CloudState, FindUpdate, Picture, Program, Shrink, Status, System, Uploads, Window, show,
};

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
    fn load_settings(&self) -> Result<Config, String> {
        Err("This is only an example.".to_owned())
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
    fn frame_maker(&self) -> fn(&Path, Duration) -> Option<Picture> {
        // Brighter towards the end.
        |_, time| {
            let light = (time.as_secs_f32() * 8.0) as u8;
            Some(Picture {
                width: 320,
                height: 180,
                rgba: [light, light / 2 + 40, 90, 255].repeat(320 * 180),
            })
        }
    }
    fn shrinker(&self) -> Shrink {
        |_, _, _, progress| {
            for part in 0..100 {
                if !progress(part as f32 / 100.0) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err("This is only an example.".to_owned())
        }
    }
    fn screens(&self) -> Vec<String> {
        vec![
            "Screen 1 (1920 x 1080)".into(),
            "Screen 2 (1280 x 1024)".into(),
        ]
    }
    fn microphones(&self) -> Vec<String> {
        ["Headset (USB)", "Microphone Array"]
            .map(str::to_owned)
            .into()
    }
    fn listen(&self, _: &str) -> Result<f32, String> {
        Ok(0.3)
    }
    fn stop_listening(&self) {}
    fn open_programs(&self) -> Vec<Program> {
        [("My little game 0.3", "little.exe"), ("Notes", "notes.exe")]
            .map(|(title, exe)| Program {
                title: title.into(),
                exe: exe.into(),
            })
            .into()
    }
    fn game_names(&self) -> Vec<String> {
        ["Celeste", "Hades"].map(str::to_owned).into()
    }
    fn add_game(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn can_start_with_windows(&self) -> bool {
        true
    }
    fn update_finder(&self) -> FindUpdate {
        || Ok(Some("9.1.0".to_owned()))
    }
    fn open_download_page(&self) -> Result<(), String> {
        Ok(())
    }
    fn cloud(&self, cloud: Cloud) -> CloudState {
        match cloud {
            Cloud::GoogleDrive => CloudState::SignedIn,
            Cloud::OneDrive => CloudState::SignedOut,
        }
    }
    fn sign_in(&self, _: Cloud, _: Arc<AtomicBool>) -> Receiver<Result<(), String>> {
        let (send, done) = channel();
        let _ = send.send(Err("This is only an example.".to_owned()));
        done
    }
    fn sign_out(&self, _: Cloud) -> Result<(), String> {
        Ok(())
    }
    fn open_cloud(&self, _: Cloud) -> Result<(), String> {
        Ok(())
    }
    fn uploads(&self) -> Uploads {
        Uploads::default()
    }
    fn games_file(&self) -> PathBuf {
        self.0.join("games.toml")
    }
    fn logs_folder(&self) -> PathBuf {
        self.0.join("logs")
    }
}

/// The right shape for Lookback, but without a real picture inside.
fn write_video(path: &Path, seconds: u32) -> Result<(), lookback_mux::Error> {
    let packets: Vec<Packet> = (0..seconds * 10)
        .map(|n| {
            let mut data = vec![7; 40_000];
            data[..5].copy_from_slice(&[0, 0, 0, 1, if n % 10 == 0 { 0x65 } else { 0x41 }]);
            Packet {
                data: data.into(),
                time: Duration::from_millis(100) * n,
                keyframe: n % 10 == 0,
            }
        })
        .collect();
    let video = Video {
        packets: &packets,
        width: 1920,
        height: 1080,
        frame_duration: Duration::from_millis(100),
        parameter_sets: &[0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 0, 1, 0x68, 0xee],
    };
    write_mp4(&mut fs::File::create(path)?, video, &[])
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
                upload_to: None,
            };
            let seconds = 15 * (i as u32 + 1);
            library.save(name, details, 0, |path| write_video(path, seconds))?;
        }
    }
    let icon = Picture {
        width: 16,
        height: 16,
        rgba: vec![255; 16 * 16 * 4],
    };
    Ok(show(Window::new(config, example), icon)?)
}
