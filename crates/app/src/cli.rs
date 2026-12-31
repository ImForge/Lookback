use std::{path::PathBuf, time::Duration};

use anyhow::Context;
use clap::{Parser, Subcommand};
use lookback_capture::{CaptureOptions, CaptureSession, Gpu, find_window, list_windows};

/// A lightweight game clipper.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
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
}

pub fn run() -> anyhow::Result<()> {
    match Cli::parse().command {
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
    }
    Ok(())
}
