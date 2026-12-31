//! Waits for games, and records each one for as long as it is open.

use std::time::{Duration, Instant};

use lookback_config::Config;
use lookback_detect::{Games, find_running};
use lookback_recorder::Recorder;

use crate::{
    library,
    session::{Hotkey, save_clip, start},
};

/// How often to look for a game. Looking takes about a millisecond.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// How long to wait after a recording could not start.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// How long the last moments stay in memory after a game closes, in case it
/// crashed at the best part.
const KEEP_AFTER_CLOSE: Duration = Duration::from_secs(60);

struct Recording {
    game: String,
    recorder: Recorder,
    ended: Option<Instant>,
}

pub fn run(config: &Config) -> anyhow::Result<()> {
    let library = library::open(config)?;
    let games = Games::load(&Config::games_path()?)?;
    let hotkey = Hotkey::register(&config.clip.hotkey)?;
    println!("Waiting for a game. Press Ctrl+C here to quit.");

    let mut recording: Option<Recording> = None;
    let mut look_at = Instant::now();
    loop {
        if hotkey.wait() {
            match &recording {
                Some(r) => save_clip(&r.recorder, &library, &r.game),
                None => println!("There is nothing to save, because no game is being recorded."),
            }
        }

        if let Some(r) = &mut recording {
            if r.recorder.is_running() {
                if !r.recorder.size_changed() {
                    continue;
                }
                println!("{} changed size, so recording starts again.", r.game);
                recording = None;
                look_at = Instant::now();
            } else if r.ended.is_none() {
                println!("{} has closed. Waiting for a game.", r.game);
                r.ended = Some(Instant::now());
            } else if r.ended.is_some_and(|at| at.elapsed() > KEEP_AFTER_CLOSE) {
                recording = None;
            }
        }

        if Instant::now() < look_at {
            continue;
        }
        look_at = Instant::now() + LOOK_EVERY;
        let Some((game, window)) = find_running(&games)? else {
            continue;
        };
        match start(&window, config) {
            Ok(recorder) => {
                println!(
                    "Recording {game}. Press {} to save the last {} seconds.",
                    config.clip.hotkey, config.clip.seconds
                );
                recording = Some(Recording {
                    game,
                    recorder,
                    ended: None,
                });
            }
            Err(error) => {
                tracing::warn!(game, %error, "could not start recording, trying again soon");
                look_at = Instant::now() + RETRY_AFTER;
            }
        }
    }
}
