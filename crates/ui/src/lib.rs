//! The window with clips and settings.
//!
//! It only knows about clips, settings and how to show them. Everything that
//! needs Windows goes through [`System`], so the window can also be opened and
//! tested on other systems.

mod clips;
mod cloud;
mod cut;
mod export;
mod games;
mod icons;
mod keys;
mod settings;
mod theme;
mod updates;
mod window;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc::Receiver},
    time::Duration,
};

use eframe::egui::{IconData, Vec2, ViewportBuilder};
use lookback_config::{Cloud, Config};
use lookback_storage::Library;

pub use window::Window;

/// The title of the window.
pub const TITLE: &str = "Lookback: clips and settings";

/// Makes a copy of the first video at the second path that takes at most some
/// bytes. It tells which part is done, and stops when it hears false.
pub type Shrink = fn(&Path, &Path, u64, &mut dyn FnMut(f32) -> bool) -> Result<(), String>;

/// Returns the newest version, if it is newer than this one.
pub type FindUpdate = fn() -> Result<Option<String>, String>;

/// What the window asks of the rest of Lookback and of Windows. Errors are
/// texts for the person.
pub trait System {
    /// Opens the clips folder that these settings name.
    fn library(&self, config: &Config) -> Result<Library, String>;
    /// The settings as they are in the file now.
    fn load_settings(&self) -> Result<Config, String>;
    fn save_settings(&self, config: &Config) -> Result<(), String>;
    /// What the part of Lookback next to the clock is doing.
    fn status(&self) -> Status;
    /// Starts that part.
    fn start(&self) -> Result<(), String>;
    /// Opens a file or folder in the program that Windows uses for it.
    fn open(&self, path: &Path) -> Result<(), String>;
    /// Opens the folder with this file selected.
    fn show_in_folder(&self, file: &Path) -> Result<(), String>;
    fn move_to_recycle_bin(&self, files: &[PathBuf]) -> Result<(), String>;
    /// Asks the person for a folder. `None` if they changed their mind.
    fn choose_folder(&self) -> Option<PathBuf>;
    /// Makes a small picture of a video. This is slow, so the window calls it
    /// from a thread of its own.
    fn thumbnailer(&self) -> fn(&Path) -> Option<Picture>;
    /// Makes a picture of one moment in a video. This is slow too.
    fn frame_maker(&self) -> fn(&Path, Duration) -> Option<Picture>;
    /// This is slow, so the window calls it from a thread of its own.
    fn shrinker(&self) -> Shrink;
    /// The names of the connected screens, the main one first.
    fn screens(&self) -> Vec<String>;
    /// The names of the connected microphones.
    fn microphones(&self) -> Vec<String>;
    /// Opens the microphone with this name, if it is not open yet, and tells
    /// how loud it was since the last call, from 0 to 1. Nothing is kept.
    fn listen(&self, microphone: &str) -> Result<f32, String>;
    /// Closes it again.
    fn stop_listening(&self);
    /// Open programs that are not in the list of games.
    fn open_programs(&self) -> Vec<Program>;
    /// The names of all games that Lookback knows.
    fn game_names(&self) -> Vec<String>;
    /// Adds a program to the person's own list of games.
    fn add_game(&self, name: &str, exe: &str) -> Result<(), String>;
    /// False for copies that keep their settings somewhere special.
    fn can_start_with_windows(&self) -> bool;
    /// This asks on the internet, so the window calls it from a thread.
    fn update_finder(&self) -> FindUpdate;
    /// Opens the web page with the newest version.
    fn open_download_page(&self) -> Result<(), String>;
    /// Whether clips can go to this place now.
    fn cloud(&self, cloud: Cloud) -> CloudState;
    /// Opens the browser to sign in. The answer comes when the person is done,
    /// or soon after the switch was set to false.
    fn sign_in(&self, cloud: Cloud, go_on: Arc<AtomicBool>) -> Receiver<Result<(), String>>;
    /// Forgets the account on this PC.
    fn sign_out(&self, cloud: Cloud) -> Result<(), String>;
    /// Opens the web page with the clips there.
    fn open_cloud(&self, cloud: Cloud) -> Result<(), String>;
    /// What the part of Lookback next to the clock is uploading.
    fn uploads(&self) -> Uploads;
    /// The person's own list of games, and the folder with logs.
    fn games_file(&self) -> PathBuf;
    fn logs_folder(&self) -> PathBuf;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudState {
    /// This copy of Lookback was built without it.
    Missing,
    SignedOut,
    SignedIn,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uploads {
    /// The clip that is being uploaded, and which part is done.
    pub clip: Option<(PathBuf, f32)>,
    /// Why nothing is uploaded, if something is wrong.
    pub text: String,
}

/// A program with an open window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// The title of its window.
    pub title: String,
    /// The name of its file, such as `game.exe`.
    pub exe: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    NotRunning,
    Waiting,
    /// The name of the game.
    Recording(String),
}

/// Red, green, blue and alpha for each pixel.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Shows the window until the person closes it.
pub fn show(window: Window, icon: Picture) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_icon(IconData {
                rgba: icon.rgba,
                width: icon.width as u32,
                height: icon.height as u32,
            })
            .with_inner_size(Vec2::new(960.0, 640.0))
            .with_min_inner_size(Vec2::new(780.0, 600.0)),
        // Windows may otherwise put the bottom of the window below the edge of
        // the screen.
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|start| {
            theme::set(&start.egui_ctx);
            Ok(Box::new(window))
        }),
    )
    .map_err(|error| error.to_string())
}
