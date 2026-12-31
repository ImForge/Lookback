use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context;
use directories::UserDirs;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use lookback_capture::find_window;
use lookback_recorder::{Recorder, Settings};
use windows::Win32::{
    System::SystemInformation::GetLocalTime,
    UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
        PeekMessageW, QS_ALLINPUT,
    },
};

/// How often to check whether the recorded window is still there.
const CHECK_EVERY_MS: u32 = 500;

#[derive(clap::Args)]
pub struct Options {
    /// Any part of the window's title; upper and lower case are the same
    title: String,
    /// How many seconds a clip lasts
    #[arg(short, long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=600))]
    seconds: u64,
    /// Frames per second
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..=240))]
    fps: u32,
    /// Video quality in megabits per second; higher looks better and uses more memory
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=200))]
    bitrate: u32,
    /// The keys that save a clip
    #[arg(long, default_value = "Ctrl+Shift+F10")]
    hotkey: String,
    /// The folder for clips [default: Lookback in your Videos folder]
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

pub fn run(options: Options) -> anyhow::Result<()> {
    let folder = match options.output {
        Some(folder) => folder,
        None => default_folder().context("no Videos folder found; choose one with --output")?,
    };
    fs::create_dir_all(&folder)
        .with_context(|| format!("could not create {}", folder.display()))?;

    let hotkey: HotKey = options
        .hotkey
        .parse()
        .with_context(|| format!("\"{}\" is not a valid hotkey", options.hotkey))?;
    let hotkeys = GlobalHotKeyManager::new()?;
    hotkeys.register(hotkey).with_context(|| {
        format!(
            "could not use {}; another program may have it, so try --hotkey",
            options.hotkey
        )
    })?;

    let window = find_window(&options.title)?;
    let recorder = Recorder::start(
        &window,
        Settings {
            length: Duration::from_secs(options.seconds),
            fps: options.fps,
            bits_per_second: options.bitrate * 1_000_000,
            cursor: !options.no_cursor,
            pc_sound: !options.no_sound,
            microphone: options.mic,
        },
    )?;
    println!(
        "Recording \"{}\". Press {} to save the last {} seconds, or Ctrl+C here to quit.",
        window.title, options.hotkey, options.seconds
    );

    while recorder.is_running() {
        wait_for_messages();
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed {
                save(&recorder, &folder);
            }
        }
    }
    recorder.stop()?;
    println!("The window was closed, so recording has stopped.");
    Ok(())
}

/// A failed save must not end the recording, so problems are only printed.
fn save(recorder: &Recorder, folder: &Path) {
    let path = free_path(folder, &local_time());
    match recorder.save_clip(&path) {
        Ok(clip) => println!(
            "Saved {:.1} seconds ({} MB) to {}",
            clip.length.as_secs_f32(),
            clip.bytes.div_ceil(1_000_000),
            path.display()
        ),
        Err(error) => eprintln!("Could not save the clip: {error}"),
    }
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

fn default_folder() -> Option<PathBuf> {
    Some(UserDirs::new()?.video_dir()?.join("Lookback"))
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

/// Adds a number if a clip was already saved in the same second.
fn free_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(format!("{name}.mp4"));
    let others = (2..).map(|n| folder.join(format!("{name} ({n}).mp4")));
    std::iter::once(first)
        .chain(others)
        .find(|path| !path.exists())
        .expect("the list of names never ends")
}
