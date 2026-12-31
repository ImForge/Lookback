use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use lookback_capture::find_window;
use lookback_config::Config;
use lookback_recorder::{Recorder, Settings};
use lookback_storage::{Details, Library};
use windows::Win32::{
    System::SystemInformation::GetLocalTime,
    UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
        PeekMessageW, QS_ALLINPUT,
    },
};

use crate::library;

/// How often to check whether the recorded window is still there.
const CHECK_EVERY_MS: u32 = 500;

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

pub fn run(options: Options, mut config: Config) -> anyhow::Result<()> {
    options.apply(&mut config);
    let library = library::open(&config)?;

    let keys = &config.clip.hotkey;
    let hotkey: HotKey = keys
        .parse()
        .with_context(|| format!("\"{keys}\" is not a valid hotkey"))?;
    let hotkeys = GlobalHotKeyManager::new()?;
    hotkeys.register(hotkey).with_context(|| {
        format!("could not use {keys}; another program may have it, so choose another hotkey")
    })?;

    let window = find_window(&options.title)?;
    let recorder = Recorder::start(
        &window,
        Settings {
            length: Duration::from_secs(config.clip.seconds),
            fps: config.capture.fps,
            bits_per_second: config.capture.bitrate_mbps * 1_000_000,
            cursor: config.capture.cursor,
            pc_sound: config.audio.pc_sound,
            microphone: config.audio.microphone,
        },
    )?;
    println!(
        "Recording \"{}\". Press {keys} to save the last {} seconds, or Ctrl+C here to quit.",
        window.title, config.clip.seconds
    );

    while recorder.is_running() {
        wait_for_messages();
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed
                && let Err(error) = save(&recorder, &library, &window.title)
            {
                // A failed save must not end the recording.
                eprintln!("The clip was not saved: {error}");
            }
        }
    }
    recorder.stop()?;
    println!("The window was closed, so recording has stopped.");
    Ok(())
}

fn save(recorder: &Recorder, library: &Library, title: &str) -> anyhow::Result<()> {
    let clip = recorder.clip().context("nothing has been recorded yet")?;
    let details = Details {
        title: title.to_owned(),
        saved_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
        length_seconds: clip.length().as_secs_f32(),
        favorite: false,
    };
    let (saved, warn) = library.save(&local_time(), details, clip.max_bytes(), |path| {
        clip.write(path)
    })?;
    println!(
        "Saved {:.1} seconds ({} MB) to {}",
        clip.length().as_secs_f32(),
        saved.bytes.div_ceil(1_000_000),
        saved.path.display()
    );
    if warn {
        println!(
            "Over {}% of your clip storage is now used.",
            library.rules().warn_at_percent
        );
    }
    Ok(())
}

/// Hotkeys arrive as window messages, which Windows only delivers to a thread
/// that asks for them.
fn wait_for_messages() {
    // SAFETY: `message` is a valid place for Windows to write to.
    unsafe {
        MsgWaitForMultipleObjectsEx(None, CHECK_EVERY_MS, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

/// Such as `2027-01-31 18-05-09`. File names cannot contain colons.
fn local_time() -> String {
    // SAFETY: this call has no requirements.
    let now = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}
