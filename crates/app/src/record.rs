use std::path::PathBuf;

use lookback_capture::find_window;
use lookback_config::Config;

use crate::{
    library,
    session::{Hotkey, save_clip, start},
};

/// Everything but the title comes from the settings file unless given here.
#[derive(clap::Args)]
pub struct Options {
    /// Any part of the window's title; upper and lower case are the same
    title: String,
    /// How many seconds a clip lasts
    #[arg(short, long, value_parser = clap::value_parser!(u64).range(1..=600))]
    seconds: Option<u64>,
    /// Frames per second
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=240))]
    fps: Option<u32>,
    /// Video quality in megabits per second; higher looks better and uses more memory
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=200))]
    bitrate: Option<u32>,
    /// The keys that save a clip, such as Ctrl+Shift+F10
    #[arg(long)]
    hotkey: Option<String>,
    /// The folder for clips
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Leave the mouse cursor out of the video
    #[arg(long)]
    no_cursor: bool,
    /// Do not record the sound that plays on the PC
    #[arg(long)]
    no_sound: bool,
    /// Also record the microphone, as a second sound track
    #[arg(long)]
    mic: bool,
}

impl Options {
    fn apply(&self, config: &mut Config) {
        fn replace<T: Clone>(setting: &mut T, given: &Option<T>) {
            if let Some(value) = given {
                *setting = value.clone();
            }
        }
        replace(&mut config.clip.seconds, &self.seconds);
        replace(&mut config.clip.hotkey, &self.hotkey);
        replace(&mut config.capture.fps, &self.fps);
        replace(&mut config.capture.bitrate_mbps, &self.bitrate);
        replace(&mut config.storage.folder, &self.output);
        config.capture.cursor &= !self.no_cursor;
        config.audio.pc_sound &= !self.no_sound;
        config.audio.microphone |= self.mic;
    }
}

/// Records one window until it closes.
pub fn run(options: &Options, mut config: Config) -> anyhow::Result<()> {
    options.apply(&mut config);
    let library = library::open(&config)?;
    let hotkey = Hotkey::register(&config.clip.hotkey)?;
    let window = find_window(&options.title)?;
    let recorder = start(&window, &config)?;
    println!(
        "Recording \"{}\". Press {} to save the last {} seconds, or Ctrl+C here to quit.",
        window.title, config.clip.hotkey, config.clip.seconds
    );

    while recorder.is_running() {
        if hotkey.wait() {
            save_clip(&recorder, &library, &window.title);
        }
    }
    recorder.stop()?;
    println!("The window was closed, so recording has stopped.");
    Ok(())
}
