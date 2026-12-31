use std::{io, path::PathBuf, process::ExitCode, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use lookback_capture::{
    CaptureOptions, CaptureSession, Gpu, Target, find_window, list_screens, list_windows,
};
use lookback_detect::Games;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::writer::MakeWriterExt;
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::{
            Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
            Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::{MB_ICONERROR, MB_OK, MESSAGEBOX_STYLE, MessageBoxW},
        },
    },
    core::{HSTRING, w},
};

use crate::{
    control::{self, Wish},
    files::{Files, Kind},
    library, record, session, watch, window,
};

/// Starts Lookback without opening its window.
pub const BACKGROUND: &str = "--background";

/// How many log files to keep. There is one for each day.
const LOG_FILES: usize = 7;

/// A lightweight game clipper.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Without a command, Lookback opens its window and records games
    #[command(subcommand)]
    command: Option<Command>,
    /// Use another settings file; the list of games and logs go next to it
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Only show the icon next to the clock, and do not open the window
    #[arg(long)]
    background: bool,
}

#[derive(Subcommand)]
enum Command {
    /// List the windows and screens that can be captured
    Windows,
    /// Save one frame of a window as a PNG
    Snapshot {
        /// Any part of the window's title; upper and lower case are the same
        title: String,
        /// Where to save the picture; an existing file is replaced
        #[arg(short, long, default_value = "snapshot.png")]
        output: PathBuf,
        /// Leave the mouse cursor out of the picture
        #[arg(long)]
        no_cursor: bool,
    },
    /// Record one window or screen, whatever it is, and save the last seconds on a hotkey
    Record(record::Options),
    /// Tell the running Lookback to save a clip
    Clip {
        /// How many seconds; without it, the first length in the settings
        seconds: Option<u64>,
    },
    /// Tell the running Lookback to start or stop recording everything
    Session,
    /// Show what the running Lookback is doing
    Status,
    /// List saved clips and how much space they use
    Clips,
    /// Protect the newest clip from being deleted to make room
    Favorite {
        /// Take the protection away again
        #[arg(long)]
        remove: bool,
    },
    /// Open only the window with clips and settings
    Window,
    /// Show where the settings, your own list of games and the logs are
    Files,
}

pub fn run() -> ExitCode {
    // SAFETY: none of these have requirements.
    unsafe {
        // Without this, Windows stretches menus and windows on sharp screens.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Lookback has no console of its own, so commands use the one they
        // were typed in. Output that goes to a file already works.
        let has_output = GetStdHandle(STD_OUTPUT_HANDLE).is_ok_and(|handle| !handle.is_invalid());
        if !has_output && std::env::args_os().len() > 1 {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }

    let cli = Cli::parse();
    let in_tray = cli.command.is_none();
    match run_command(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:?}");
            if in_tray {
                tracing::error!("Lookback has stopped: {error:?}");
                message(&format!("Lookback has stopped.\n\n{error:#}"), MB_ICONERROR);
            }
            ExitCode::FAILURE
        }
    }
}

fn run_command(cli: Cli) -> anyhow::Result<()> {
    let files = match &cli.config {
        Some(config) => Files::next_to(config, Kind::Chosen)?,
        None => Files::new()?,
    };
    let Some(command) = cli.command else {
        let Some(_running) = only_one(&files)? else {
            // Someone who starts Lookback again wants to see it.
            return if cli.background {
                Ok(())
            } else {
                window::open(&files)
            };
        };
        log_to_file(&files)?;
        // Create the settings file before the window looks for it too.
        files.load_config()?;
        if !cli.background
            && let Err(error) = window::open(&files)
        {
            tracing::warn!("could not open the window: {error:#}");
        }
        return watch::run(files);
    };
    tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(io::stderr)
        .init();
    let load_config = || files.load_config();
    match command {
        Command::Windows => {
            for (i, screen) in list_screens()?.iter().enumerate() {
                println!("{}", session::screen_name(i, screen));
            }
            for window in list_windows()? {
                println!("{:>8}  {}", window.process_id, window.title);
            }
        }
        Command::Snapshot {
            title,
            output,
            no_cursor,
        } => {
            let window = find_window(&title)?;
            let options = CaptureOptions { cursor: !no_cursor };
            let mut session =
                CaptureSession::start(&Gpu::new()?, &Target::Window(window.clone()), options)?;
            let image = session.next_frame(Duration::from_secs(3))?.to_image()?;
            image
                .save_png(&output)
                .with_context(|| format!("could not save {}", output.display()))?;
            println!(
                "Saved \"{}\" ({}x{}) to {}",
                window.title,
                image.width(),
                image.height(),
                output.display()
            );
        }
        Command::Record(options) => record::run(&options, load_config()?)?,
        Command::Clip { seconds } => println!("{}", control::ask(&files, Wish::Clip(seconds))?),
        Command::Session => println!("{}", control::ask(&files, Wish::Session)?),
        Command::Status => println!("{}", control::ask(&files, Wish::Status)?),
        Command::Clips => library::list(&load_config()?)?,
        Command::Favorite { remove } => {
            let path = library::favorite(&load_config()?, !remove)?;
            let now = if remove { "no longer" } else { "now" };
            println!("{} is {now} a favorite", path.display());
        }
        Command::Window => window::show(&files)?,
        Command::Files => {
            load_config()?;
            Games::load(&files.games)?;
            println!("Settings: {}", files.config.display());
            println!("Your games: {}", files.games.display());
            println!("Logs: {}", files.logs.display());
        }
    }
    Ok(())
}

/// Two copies would record everything twice. Returns `None` if there is one
/// already. Copies with other settings files may run next to each other.
fn only_one(files: &Files) -> anyhow::Result<Option<HANDLE>> {
    // SAFETY: the name is valid text. Windows closes the handle when Lookback
    // ends, however it ends.
    unsafe {
        let mutex = CreateMutexW(None, false, &mutex_name(files))?;
        Ok((GetLastError() != ERROR_ALREADY_EXISTS).then_some(mutex))
    }
}

/// Whether the part of Lookback next to the clock is running.
pub fn is_running(files: &Files) -> bool {
    // SAFETY: the name is valid text, and the handle is closed right away.
    unsafe {
        let mutex = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &mutex_name(files));
        mutex.is_ok_and(|mutex| CloseHandle(mutex).is_ok())
    }
}

fn mutex_name(files: &Files) -> HSTRING {
    // The name of a mutex cannot contain backslashes after the first part.
    let path = files.config.to_string_lossy().to_lowercase();
    HSTRING::from(format!("Local\\Lookback {}", path.replace('\\', "/")))
}

fn log_to_file(files: &Files) -> anyhow::Result<()> {
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("lookback")
        .filename_suffix("log")
        .max_log_files(LOG_FILES)
        .build(&files.logs)
        .with_context(|| format!("could not write logs to {}", files.logs.display()))?;
    tracing_subscriber::fmt()
        .with_target(false)
        .with_ansi(false)
        .with_writer(file.and(io::stderr))
        .init();
    // Without a console, nobody would see why a thread crashed.
    std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Lookback has started");
    Ok(())
}

fn message(text: &str, icon: MESSAGEBOX_STYLE) {
    // SAFETY: both texts are valid.
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Lookback"), MB_OK | icon);
    }
}
