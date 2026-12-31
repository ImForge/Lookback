use std::path::PathBuf;

use lookback_capture::{Target, find_window};
use lookback_config::{Config, Length};

use crate::{
    hotkeys::{Hotkeys, Purpose, wait_for_messages},
    session::{Microphone, Waiting, find_screen, save_clip, start},
};

/// Everything but the title comes from the settings file unless given here.
#[derive(clap::Args)]
pub struct Options {
    /// Any part of the window's title; upper and lower case are the same
    #[arg(required_unless_present = "screen")]
    title: Option<String>,
    /// Record this whole screen instead of a window; 1 is the main screen
    #[arg(long, conflicts_with = "title")]
    screen: Option<usize>,
    /// How many seconds a clip lasts
    #[arg(short, long, value_parser = clap::value_parser!(u64).range(1..=600))]
    seconds: Option<u64>,
    /// Frames per second
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=240))]
    fps: Option<u32>,
    /// Video quality in megabits per second; higher looks better and uses more memory
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=200))]
    bitrate: Option<u32>,
    /// The largest height of the video in pixels; taller windows are made smaller
    #[arg(long, value_parser = clap::value_parser!(u32).range(240..=2160))]
    max_height: Option<u32>,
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
    /// Record the microphone, also if the settings leave it out
    #[arg(long, conflicts_with = "no_mic")]
    mic: bool,
    /// Do not record the microphone
    #[arg(long)]
    no_mic: bool,
}

impl Options {
    fn apply(&self, config: &mut Config) {
        fn replace<T: Clone>(setting: &mut T, given: &Option<T>) {
            if let Some(value) = given {
                *setting = value.clone();
            }
        }
        if self.seconds.is_some() || self.hotkey.is_some() {
            // One length that was asked for replaces the list.
            let mut length: Length = config.clip.lengths.swap_remove(0);
            replace(&mut length.seconds, &self.seconds);
            replace(&mut length.hotkey, &self.hotkey);
            config.clip.lengths = vec![length];
        }
        replace(&mut config.capture.fps, &self.fps);
        replace(&mut config.capture.max_height, &self.max_height);
        replace(&mut config.capture.bitrate_mbps, &self.bitrate);
        replace(&mut config.storage.folder, &self.output);
        config.capture.cursor &= !self.no_cursor;
        config.audio.pc_sound &= !self.no_sound;
        config.audio.microphone |= self.mic;
        config.audio.microphone &= !self.no_mic;
    }
}

/// Records one window until it closes, or one screen.
pub fn run(options: &Options, mut config: Config) -> anyhow::Result<()> {
    options.apply(&mut config);
    let mut problem = None;
    let hotkeys = Hotkeys::new(&config, |error| problem = Some(error))?;
    if let Some(problem) = problem {
        return Err(problem);
    }
    let (name, target) = match options.screen {
        Some(number) => (format!("Screen {number}"), find_screen(number)?),
        None => {
            let window = find_window(options.title.as_deref().unwrap_or_default())?;
            (window.title.clone(), Target::Window(window))
        }
    };
    let recorder = start(&target, &config)?;
    println!("Recording \"{name}\". Press Ctrl+C here to quit.");
    for Length { seconds, hotkey } in &config.clip.lengths {
        println!("{hotkey} saves the last {seconds} seconds.");
    }

    let mut waiting = Waiting::default();
    let mut microphone = Microphone::new(&config);
    let mut running = true;
    while running {
        recorder.set_microphone_volume(microphone.volume(&config));
        wait_for_messages();
        running = recorder.is_running();
        for (purpose, down) in hotkeys.changes() {
            match purpose {
                Purpose::Save(seconds) if down => waiting.add(seconds, &config),
                // Only the program next to the clock does sessions.
                Purpose::Save(_) | Purpose::Session => {}
                Purpose::Microphone => {
                    if let Some(on) = microphone.follow(down, &config) {
                        println!("The microphone is {}.", if on { "on" } else { "off" });
                    }
                }
            }
        }
        for seconds in waiting.due(!running) {
            // A failed save must not end the recording.
            match save_clip(&recorder, &config, &name, seconds) {
                Ok(saved) => {
                    println!(
                        "Saved {:.1} seconds ({} MB) to {}",
                        saved.seconds,
                        saved.clip.bytes.div_ceil(1_000_000),
                        saved.clip.path.display()
                    );
                    if let Some(warning) = saved.warning {
                        println!("{warning}");
                    }
                }
                Err(error) => eprintln!("The clip was not saved: {error:#}"),
            }
        }
    }
    recorder.stop()?;
    println!("The window was closed, so recording has stopped.");
    Ok(())
}
