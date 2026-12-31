use std::{io, path::PathBuf, process::ExitCode, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use lookback_capture::{CaptureOptions, CaptureSession, Gpu, find_window, list_windows};
use lookback_detect::Games;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::writer::MakeWriterExt;
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::{
            Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
            Threading::CreateMutexW,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::{
                MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MESSAGEBOX_STYLE, MessageBoxW,
            },
        },
    },
    core::{HSTRING, w},
};

use crate::{files::Files, library, record, settings, watch};

/// How many log files to keep. There is one for each day.
const LOG_FILES: usize = 7;

/// A lightweight game clipper.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Without a command, Lookback sits next to the clock and records games
    #[command(subcommand)]
    command: Option<Command>,
    /// Use another settings file; the list of games and logs go next to it
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// List the windows that can be captured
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
    /// Record one window, whatever it is, and save the last seconds on a hotkey
    Record(record::Options),
    /// List saved clips and how much space they use
    Clips,
    /// Protect the newest clip from being deleted to make room
    Favorite {
        /// Take the protection away again
        #[arg(long)]
        remove: bool,
    },
    /// Open the settings window, and show where the files are
    Settings,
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
        Some(config) => Files::next_to(config)?,
        None => Files::new()?,
    };
    let Some(command) = cli.command else {
        let Some(_running) = only_one(&files)? else {
            let text = "Lookback is already running. Look for its icon next to the clock.";
            message(text, MB_ICONINFORMATION);
            return Ok(());
        };
        log_to_file(&files)?;
        return watch::run(files);
    };
    tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(io::stderr)
        .init();
    let load_config = || files.load_config();
    match command {
        Command::Windows => {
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
            let mut session = CaptureSession::start(&Gpu::new()?, &window, options)?;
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
        Command::Clips => library::list(&load_config()?)?,
        Command::Favorite { remove } => {
            let path = library::favorite(&load_config()?, !remove)?;
            let now = if remove { "no longer" } else { "now" };
            println!("{} is {now} a favorite", path.display());
        }
        Command::Settings => {
            load_config()?;
            Games::load(&files.games)?;
            println!("Settings: {}", files.config.display());
            println!("Your games: {}", files.games.display());
            println!("Logs: {}", files.logs.display());
            settings::show(&files)?;
        }
    }
    Ok(())
}

/// Two copies would record everything twice. Returns `None` if there is one
/// already. Copies with other settings files may run next to each other.
fn only_one(files: &Files) -> anyhow::Result<Option<HANDLE>> {
    // The name of a mutex cannot contain backslashes after the first part.
    let path = files.config.to_string_lossy().to_lowercase();
    let name = format!("Local\\Lookback {}", path.replace('\\', "/"));
    // SAFETY: the name is valid text. Windows closes the handle when Lookback
    // ends, however it ends.
    unsafe {
        let mutex = CreateMutexW(None, false, &HSTRING::from(name))?;
        Ok((GetLastError() != ERROR_ALREADY_EXISTS).then_some(mutex))
    }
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
