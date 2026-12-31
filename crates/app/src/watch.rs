//! What Lookback does all day: it waits for games, records each one for as
//! long as it is open, and answers the hotkeys and the tray icon.

use std::{
    fs,
    time::{Duration, Instant, SystemTime},
};

use lookback_capture::Target;
use lookback_config::Config;
use lookback_detect::{Games, find_running};
use lookback_recorder::Recorder;

use crate::{
    autostart,
    files::Files,
    hotkeys::{Hotkeys, wait_for_messages},
    library, notify,
    session::{find_screen, save_clip, start},
    tray::{Action, Tray},
    window,
};

/// How often to look for a game and for changed settings. Looking takes about
/// a millisecond.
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

pub fn run(files: Files) -> anyhow::Result<()> {
    notify::set_up();
    let mut watcher = Watcher::new(files)?;
    tracing::info!("waiting for a game");
    loop {
        wait_for_messages();
        for seconds in watcher.hotkeys.pressed() {
            watcher.save(seconds);
        }
        for action in watcher.tray.actions() {
            match action {
                Action::Quit => return Ok(()),
                action => watcher.act(action),
            }
        }
        let mouse = watcher.tray.mouse();
        if mouse.entered {
            watcher.show_usage();
        }
        if mouse.clicked {
            watcher.act(Action::OpenWindow);
        }
        watcher.follow_recording();
        if Instant::now() >= watcher.look_at {
            watcher.look_at = Instant::now() + LOOK_EVERY;
            watcher.follow_settings();
            watcher.look_for_game()?;
        }
    }
}

struct Watcher {
    files: Files,
    /// When the settings and the list of games were last changed.
    changed: [Option<SystemTime>; 2],
    config: Config,
    games: Games,
    hotkeys: Hotkeys,
    tray: Tray,
    recording: Option<Recording>,
    look_at: Instant,
    /// The game that could not be recorded, to report that only once.
    failed: Option<String>,
    /// The same for a game that only gives a black picture.
    black: Option<String>,
}

impl Watcher {
    fn new(files: Files) -> anyhow::Result<Self> {
        let config = files.load_config()?;
        let games = Games::load(&files.games)?;
        let watcher = Self {
            changed: last_changes(&files),
            hotkeys: ask_for_hotkeys(&config)?,
            tray: Tray::new(&config.clip.lengths)?,
            recording: None,
            look_at: Instant::now(),
            failed: None,
            black: None,
            files,
            config,
            games,
        };
        watcher.show_usage();
        watcher.show_recording();
        watcher.start_with_windows();
        Ok(watcher)
    }

    /// Follows the setting. Copies with a settings file of their own, such as
    /// for testing, never start with Windows.
    fn start_with_windows(&self) {
        if !self.files.are_default {
            return;
        }
        if let Err(error) = autostart::set(self.config.general.start_with_windows) {
            tracing::warn!("could not change the start of Windows: {error:#}");
        }
    }

    fn act(&mut self, action: Action) {
        let result = match action {
            Action::Save(seconds) => {
                self.save(seconds);
                Ok(())
            }
            Action::FavoriteLast(favorite) => {
                let result = library::favorite(&self.config, favorite);
                self.show_usage();
                result.map(|_| ())
            }
            Action::OpenClips => {
                library::open(&self.config).and_then(|library| window::open_path(library.folder()))
            }
            Action::OpenLogs => window::open_path(&self.files.logs),
            Action::OpenWindow => window::open(&self.files),
            Action::Quit => Ok(()),
        };
        if let Err(error) = result {
            self.problem("That did not work", &format!("{error:#}"));
        }
    }

    fn save(&self, seconds: u64) {
        let Some(recording) = &self.recording else {
            let text = "No game is being recorded right now.";
            return self.problem("There is nothing to save", text);
        };
        let title = self.title(recording);
        match save_clip(&recording.recorder, &self.config, &title, seconds) {
            Ok(saved) => {
                let mut text = format!("The last {:.0} seconds", saved.seconds);
                if let Some(warning) = saved.warning {
                    text = format!("{text}. {warning}");
                }
                notify::saved(
                    &self.config.notifications,
                    &format!("Clip saved: {title}"),
                    &text,
                    &saved.clip.path,
                );
            }
            Err(error) => self.problem("The clip was not saved", &format!("{error:#}")),
        }
        self.show_usage();
    }

    /// What a clip is named after. A whole screen may show a game.
    fn title(&self, recording: &Recording) -> String {
        let game = match self.config.capture.screen {
            0 => None,
            _ => find_running(&self.games).ok().flatten(),
        };
        game.map_or_else(|| recording.game.clone(), |(game, _)| game)
    }

    fn problem(&self, title: &str, text: &str) {
        notify::problem(&self.config.notifications, title, text);
    }

    fn show_usage(&self) {
        let usage = library::usage(&self.config)
            .inspect_err(|error| tracing::warn!("could not read the clips folder: {error:#}"))
            .ok();
        if let Err(error) = self.tray.show_usage(usage.as_ref()) {
            tracing::warn!("could not update the menu: {error:#}");
        }
    }

    /// Shows in the tray what `recording` holds now.
    fn show_recording(&self) {
        let running = self.recording.as_ref().filter(|r| r.ended.is_none());
        let shown = self.tray.show_recording(running.map(|r| r.game.as_str()));
        if let Err(error) = shown {
            tracing::warn!("could not update the icon: {error:#}");
        }
        let game = running.map(|r| r.game.as_str());
        if let Err(error) = window::write_status(&self.files, game) {
            tracing::warn!(%error, "the window may show an old status");
        }
        self.tray.allow_saving(self.recording.is_some());
    }

    fn follow_recording(&mut self) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        if recording.recorder.is_running() {
            if !recording.recorder.size_changed() {
                // A whole screen may well be black for a while.
                if self.config.capture.screen == 0
                    && recording.recorder.only_black()
                    && self.black.as_ref() != Some(&recording.game)
                {
                    let game = recording.game.clone();
                    let text = "Clips of it will be black too. Choose borderless or windowed \
                                mode in the game's video settings.";
                    self.problem(&format!("{game} gives a black picture"), text);
                    self.black = Some(game);
                }
                return;
            }
            tracing::info!(
                game = recording.game,
                "changed size, so recording starts again"
            );
            self.recording = None;
            self.look_at = Instant::now();
        } else if let Some(ended) = recording.ended {
            if ended.elapsed() < KEEP_AFTER_CLOSE {
                return;
            }
            self.recording = None;
        } else {
            tracing::info!(game = recording.game, "closed, waiting for a game");
            recording.ended = Some(Instant::now());
        }
        self.show_recording();
    }

    fn look_for_game(&mut self) -> anyhow::Result<()> {
        if self.recording.as_ref().is_some_and(|r| r.ended.is_none()) {
            return Ok(());
        }
        let found = match self.config.capture.screen {
            0 => find_running(&self.games)?.map(|(game, window)| (game, Target::Window(window))),
            // It may be a screen that is only connected at times.
            number => find_screen(number as usize)
                .ok()
                .map(|screen| (format!("Screen {number}"), screen)),
        };
        let Some((game, target)) = found else {
            self.failed = None;
            self.black = None;
            return Ok(());
        };
        match start(&target, &self.config) {
            Ok(recorder) => {
                tracing::info!(game, "recording a game");
                self.failed = None;
                self.recording = Some(Recording {
                    game,
                    recorder,
                    ended: None,
                });
                self.show_recording();
            }
            Err(error) => {
                self.look_at = Instant::now() + RETRY_AFTER;
                if self.failed.as_ref() != Some(&game) {
                    let title = format!("Could not record {game}");
                    self.problem(&title, &format!("{error}. Lookback keeps trying."));
                    self.failed = Some(game);
                }
            }
        }
        Ok(())
    }

    /// Uses changed settings right away.
    fn follow_settings(&mut self) {
        let changed = last_changes(&self.files);
        if changed == self.changed {
            return;
        }
        self.changed = changed;
        if let Err(error) = self.use_new_settings() {
            let text = format!("{error:#}\nThe old settings stay in use.");
            self.problem("The new settings do not work", &text);
        }
        self.show_usage();
    }

    fn use_new_settings(&mut self) -> anyhow::Result<()> {
        // Read both before changing anything.
        let config = self.files.load_config()?;
        self.games = Games::load(&self.files.games)?;
        let old = std::mem::replace(&mut self.config, config);
        let new = &self.config;
        tracing::info!("using new settings");

        if old.clip != new.clip {
            self.tray.set_lengths(&new.clip.lengths)?;
            self.hotkeys = {
                // Give the old keys back first, in case they are used again.
                self.hotkeys.clear();
                ask_for_hotkeys(new)?
            };
        }
        if old.general != new.general {
            self.start_with_windows();
        }
        let restart = old.capture != new.capture
            || old.audio != new.audio
            || old.longest_clip() != new.longest_clip();
        if restart && self.recording.as_ref().is_some_and(|r| r.ended.is_none()) {
            self.recording = None;
        }
        self.show_recording();
        Ok(())
    }
}

/// Keys that another program has are reported, and the others still work.
fn ask_for_hotkeys(config: &Config) -> anyhow::Result<Hotkeys> {
    let mut hotkeys = Hotkeys::new()?;
    for length in &config.clip.lengths {
        if let Err(error) = hotkeys.add(length) {
            let text = format!("{error}. You can choose other keys in the settings.");
            notify::problem(&config.notifications, "A hotkey does not work", &text);
        }
    }
    Ok(hotkeys)
}

fn last_changes(files: &Files) -> [Option<SystemTime>; 2] {
    [&files.config, &files.games].map(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
}
