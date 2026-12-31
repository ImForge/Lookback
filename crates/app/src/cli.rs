use std::{path::PathBuf, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use lookback_capture::{CaptureOptions, CaptureSession, Gpu, find_window, list_windows};
use lookback_config::Config;
use lookback_detect::Games;

use crate::{library, record, watch};

/// A lightweight game clipper.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Without a command, Lookback waits for a game and records it
    #[command(subcommand)]
    command: Option<Command>,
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
    /// Show where the settings and your own list of games are
    Settings,
}

pub fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let Some(command) = Cli::parse().command else {
        return watch::run(&load_config()?);
    };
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
        Command::Favorite { remove } => library::favorite(&load_config()?, !remove)?,
        Command::Settings => {
            load_config()?;
            let games = Config::games_path()?;
            Games::load(&games)?;
            println!("Settings: {}", Config::default_path()?.display());
            println!("Your games: {}", games.display());
        }
    }
    Ok(())
}

fn load_config() -> anyhow::Result<Config> {
    Ok(Config::load(&Config::default_path()?)?)
}
