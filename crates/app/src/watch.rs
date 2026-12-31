//! What Lookback does all day: it waits for games, records each one for as
//! long as it is open, and answers the hotkeys and the tray icon.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant, SystemTime},
};

use lookback_capture::Target;
use lookback_config::Config;
use lookback_detect::{Games, find_running};
use lookback_recorder::Recorder;
use lookback_storage::{Clip, LongClip, size_text};

use crate::{
    account, autostart,
    control::{self, Answer, Asked, Wish},
    files::{Files, Kind},
    hotkeys::{Hotkeys, Purpose, wait_for_messages},
    library, notify,
    session::{
        Microphone, Waiting, destination, find_screen, recover_sessions, save_clip, start,
        start_session, stop_session, talk_keys,
    },
    tray::{Action, Tray},
    upload::{News, Uploader},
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
    waiting: Waiting,
    /// What is being written to the disk.
    session: Option<LongClip>,
}

pub fn run(files: Files) -> anyhow::Result<()> {
    notify::set_up();
    let mut watcher = Watcher::new(files)?;
    let wishes = control::listen(&watcher.files)
        .inspect_err(|error| tracing::warn!("other programs cannot control Lookback: {error:#}"))
        .ok();
    tracing::info!("waiting for a game");
    loop {
        wait_for_messages();
        for (purpose, down) in watcher.hotkeys.changes() {
            watcher.follow_keys(purpose, down);
        }
        for action in watcher.tray.actions() {
            match action {
                Action::Quit => {
                    watcher.save_waiting(true);
                    watcher.end_session();
                    return Ok(());
                }
                action => watcher.act(action),
            }
        }
        for Asked { wish, answer } in wishes.iter().flat_map(|wishes| wishes.try_iter()) {
            // The other program may have given up.
            let _ = answer.send(watcher.grant(wish));
        }
        let mouse = watcher.tray.mouse();
        if mouse.entered {
            watcher.show_usage();
        }
        if mouse.clicked {
            watcher.act(Action::OpenWindow);
        }
        watcher.save_waiting(false);
        watcher.follow_recording();
        watcher.follow_session();
        watcher.follow_uploads();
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
    settings: Config,
    /// The same, with what is different for the game in `recording`.
    config: Config,
    games: Games,
    hotkeys: Hotkeys,
    tray: Tray,
    recording: Option<Recording>,
    microphone: Microphone,
    uploader: Uploader,
    /// Whether there should be a session, as soon as there is something to
    /// record.
    session_wanted: bool,
    look_at: Instant,
    /// The game that could not be recorded, to report that only once.
    failed: Option<String>,
    /// The same for a game that only gives a black picture.
    black: Option<String>,
    /// The same for a game whose picture stands still.
    stuck: Option<String>,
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
            microphone: Microphone::new(),
            uploader: Uploader::start(&files),
            session_wanted: config.session.automatic,
            look_at: Instant::now(),
            failed: None,
            black: None,
            stuck: None,
            files,
            settings: config.clone(),
            config,
            games,
        };
        watcher.show_usage();
        watcher.show_recording();
        watcher.start_with_windows();
        watcher.recover_sessions();
        watcher.upload();
        Ok(watcher)
    }

    /// Follows the setting. Portable copies and those with a settings file
    /// of their own, such as for testing, never start with Windows.
    fn start_with_windows(&self) {
        if self.files.kind != Kind::Normal {
            return;
        }
        if let Err(error) = autostart::set(self.config.general.start_with_windows) {
            tracing::warn!("could not change the start of Windows: {error:#}");
        }
    }

    fn act(&mut self, action: Action) {
        let result = match action {
            Action::Save(seconds) => {
                self.ask_to_save(seconds);
                Ok(())
            }
            Action::Session => {
                self.toggle_session();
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

    /// Does what another program asked for.
    fn grant(&mut self, wish: Wish) -> Answer {
        let recording = self.recording.as_ref();
        let game = recording.filter(|r| r.ended.is_none()).map(|r| &r.game);
        match wish {
            Wish::Status => Ok(match game {
                Some(game) => format!("Recording {game}"),
                None => "Waiting for a game".to_owned(),
            }),
            Wish::Clip(seconds) => {
                let longest = self.config.longest_clip();
                let usual = self
                    .config
                    .clip
                    .lengths
                    .first()
                    .map_or(longest, |l| l.seconds);
                let seconds = seconds.unwrap_or(usual);
                if !(1..=longest).contains(&seconds) {
                    return Err(format!("Only the last {longest} seconds are kept"));
                }
                let possible = recording.is_some();
                self.ask_to_save(seconds);
                match possible {
                    true => Ok(format!("Saving the last {seconds} seconds")),
                    false => Err("No game is being recorded right now".to_owned()),
                }
            }
            Wish::Session => {
                if game.is_none() {
                    return Err("No game is being recorded right now".to_owned());
                }
                self.toggle_session();
                Ok(match self.session_wanted {
                    true => "Recording the whole session".to_owned(),
                    false => "The session has ended".to_owned(),
                })
            }
        }
    }

    fn follow_keys(&mut self, purpose: Purpose, down: bool) {
        match purpose {
            Purpose::Save(seconds) if down => self.ask_to_save(seconds),
            Purpose::Session if down => self.toggle_session(),
            Purpose::Save(_) | Purpose::Session => {}
            Purpose::Microphone => {
                let changed = self.microphone.follow(down);
                self.set_microphone();
                if let Some(on) = changed {
                    let title = format!("Microphone {}", if on { "on" } else { "off" });
                    let text = "This is only about your clips, not about voice chat.";
                    notify::quietly(&self.config.notifications, &title, text);
                }
            }
        }
    }

    fn set_microphone(&self) {
        if let Some(recording) = &self.recording {
            let volume = self.microphone.volume(&self.config);
            recording.recorder.set_microphone_volume(volume);
        }
    }

    /// Saves right away, unless the settings ask for some moments more.
    fn ask_to_save(&mut self, seconds: u64) {
        let Some(recording) = &mut self.recording else {
            let text = "No game is being recorded right now.";
            return self.problem("There is nothing to save", text);
        };
        recording.waiting.add(seconds, &self.config);
        let over = recording.ended.is_some();
        self.save_waiting(over);
    }

    /// Saves the clips that have waited long enough, or all of them.
    fn save_waiting(&mut self, all: bool) {
        let due = match &mut self.recording {
            Some(recording) => recording.waiting.due(all),
            None => Vec::new(),
        };
        for seconds in due {
            self.save(seconds);
        }
    }

    /// Forgets the last moments, after saving what was still asked for.
    fn end_recording(&mut self) {
        self.save_waiting(true);
        self.end_session();
        self.recording = None;
        let settings = self.settings.clone();
        if let Err(error) = self.use_config(settings) {
            tracing::warn!("could not go back to the general settings: {error:#}");
        }
    }

    /// Changes the keys and the menu if needed.
    fn use_config(&mut self, new: Config) -> anyhow::Result<()> {
        let old = std::mem::replace(&mut self.config, new);
        let new = &self.config;
        let other_lengths = old.clip.lengths != new.clip.lengths;
        if other_lengths {
            self.tray.set_lengths(&new.clip.lengths)?;
            self.tray.allow_saving(self.recording.is_some());
        }
        if other_lengths || old.hotkeys() != new.hotkeys() {
            // Give the old keys back first, in case they are used again.
            self.hotkeys.clear();
            self.hotkeys = ask_for_hotkeys(new)?;
        }
        Ok(())
    }

    fn save(&self, seconds: u64) {
        let Some(recording) = &self.recording else {
            return;
        };
        let title = self.title(recording);
        match save_clip(&recording.recorder, &self.config, &title, seconds) {
            Ok(saved) => {
                let mut text = format!("The last {:.0} seconds", saved.seconds);
                if let Some(next) = self.next_stop(&saved.clip) {
                    text = format!("{text}. {next}");
                }
                if let Some(warning) = saved.warning {
                    text = format!("{text}. {warning}");
                }
                notify::saved(
                    &self.config.notifications,
                    &format!("Clip saved: {title}"),
                    &text,
                    stays(&saved.clip),
                );
                self.upload();
            }
            Err(error) => self.problem("The clip was not saved", &format!("{error:#}")),
        }
        self.show_usage();
    }

    /// Tells what happens with a clip that does not stay on this PC.
    fn next_stop(&self, clip: &Clip) -> Option<String> {
        let cloud = destination(clip)?;
        let name = cloud.name();
        Some(if !account::is_signed_in(&self.files, cloud) {
            format!("It waits on this PC until you sign in to {name}")
        } else if self.settings.storage.upload_after_game {
            format!("It goes to {name} when you close the game")
        } else {
            format!("It goes to {name} now")
        })
    }

    /// Lets the uploads know what changed. A whole screen is recorded all the
    /// time, so that does not count as a game.
    fn upload(&self) {
        let running = self.recording.as_ref().is_some_and(|r| r.ended.is_none());
        let playing = running && self.config.capture.screen == 0;
        self.uploader.follow(&self.settings, playing);
    }

    fn follow_uploads(&self) {
        let notifications = &self.settings.notifications;
        for news in self.uploader.news() {
            match news {
                News::Uploaded { cloud, name, link } => {
                    let title = format!("Now in {}", cloud.name());
                    notify::uploaded(notifications, &title, &name, link.as_deref());
                    self.show_usage();
                }
                News::Problem { title, text } => self.problem(&title, &text),
            }
        }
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
        self.show_session();
        self.upload();
    }

    fn show_session(&self) {
        let recording = self.recording.as_ref();
        self.tray.show_session(
            recording.is_some_and(|r| r.ended.is_none()),
            recording.is_some_and(|r| r.session.is_some()),
        );
    }

    fn toggle_session(&mut self) {
        let recording = self.recording.as_ref().filter(|r| r.ended.is_none());
        let Some(recording) = recording else {
            let text = "No game is being recorded right now.";
            return self.problem("There is no session to record", text);
        };
        let running = recording.session.is_some();
        self.session_wanted = !running;
        if running {
            self.end_session();
        } else {
            self.follow_session();
        }
    }

    /// Starts a session if there should be one, and notices when it ended by
    /// itself.
    fn follow_session(&mut self) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        if recording.session.is_some() {
            if !recording.recorder.is_session_running() {
                self.session_wanted = false;
                self.end_session();
            }
            return;
        }
        if !self.session_wanted || recording.ended.is_some() {
            return;
        }
        match start_session(&mut recording.recorder, &self.config, &recording.game) {
            // Try again in a moment.
            Ok(None) => return,
            Ok(Some(long)) => {
                recording.session = Some(long);
                let title = format!("Recording all of {}", recording.game);
                let text = "It goes to the disk until you stop it or close the game.";
                notify::quietly(&self.config.notifications, &title, text);
            }
            Err(error) => {
                self.session_wanted = false;
                self.problem("The session is not recorded", &format!("{error:#}"));
            }
        }
        self.show_session();
    }

    /// Completes the file of the session, if there is one.
    fn end_session(&mut self) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        let Some(long) = recording.session.take() else {
            return;
        };
        let game = recording.game.clone();
        match stop_session(&mut recording.recorder, &self.config, long) {
            Ok((clip, why)) => {
                let seconds = clip.details.as_ref().map_or(0.0, |d| d.length_seconds);
                let (minutes, seconds) = (seconds as u64 / 60, seconds as u64 % 60);
                let text = format!(
                    "{minutes}:{seconds:02} long, {}. {} {}",
                    size_text(clip.bytes),
                    why.unwrap_or_default(),
                    self.next_stop(&clip).unwrap_or_default()
                );
                notify::saved(
                    &self.config.notifications,
                    &format!("Session saved: {game}"),
                    text.trim_end(),
                    stays(&clip),
                );
                self.upload();
            }
            Err(error) => self.problem("The session was not saved", &format!("{error:#}")),
        }
        self.show_usage();
        self.show_session();
    }

    fn recover_sessions(&self) {
        match recover_sessions(&self.config) {
            Ok(clips) => {
                for clip in clips {
                    tracing::info!(path = %clip.path.display(), "repaired a session");
                    let title = "A session was cut short, and is repaired";
                    notify::saved(
                        &self.config.notifications,
                        title,
                        "You find it with your clips.",
                        stays(&clip),
                    );
                }
            }
            Err(error) => tracing::warn!("could not look for old sessions: {error:#}"),
        }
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
                } else if recording.recorder.is_stuck()
                    && self.stuck.as_ref() != Some(&recording.game)
                {
                    let game = recording.game.clone();
                    let text = "Windows gives no new pictures of it, so clips would stand \
                                still. Borderless or windowed mode in the game's video \
                                settings helps.";
                    self.problem(&format!("{game} cannot be recorded in full screen"), text);
                    self.stuck = Some(game);
                }
                return;
            }
            tracing::info!(
                game = recording.game,
                "changed size, so recording starts again"
            );
            self.end_recording();
            self.look_at = Instant::now();
        } else if let Some(ended) = recording.ended {
            if ended.elapsed() < KEEP_AFTER_CLOSE {
                return;
            }
            self.end_recording();
        } else {
            tracing::info!(game = recording.game, "closed, waiting for a game");
            recording.ended = Some(Instant::now());
            self.save_waiting(true);
            self.end_session();
            // The next game starts like the settings say.
            self.session_wanted = self.settings.session.automatic;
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
            self.stuck = None;
            return Ok(());
        };
        self.use_config(self.settings.for_game(&game))?;
        match start(&target, &self.config) {
            Ok(recorder) => {
                tracing::info!(game, "recording a game");
                self.failed = None;
                self.recording = Some(Recording {
                    game,
                    recorder,
                    ended: None,
                    waiting: Waiting::default(),
                    session: None,
                });
                self.set_microphone();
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
        tracing::info!("using new settings");
        let general = config.general != self.settings.general;
        let automatic = config.session.automatic;
        if automatic != self.settings.session.automatic {
            self.session_wanted = automatic;
        }
        self.settings = config;
        if general {
            self.start_with_windows();
        }

        let game = self.recording.as_ref().map(|r| r.game.as_str());
        let new = self.settings.for_game(game.unwrap_or_default());
        let old = &self.config;
        let restart = old.capture != new.capture
            || sources(old) != sources(&new)
            || old.longest_clip() != new.longest_clip();
        if restart && self.recording.as_ref().is_some_and(|r| r.ended.is_none()) {
            self.end_recording();
        } else {
            self.use_config(new)?;
        }
        self.microphone = Microphone::new();
        self.set_microphone();
        self.show_recording();
        Ok(())
    }
}

/// The place of a clip, if it stays on this PC.
fn stays(clip: &Clip) -> Option<&Path> {
    destination(clip).is_none().then_some(&clip.path)
}

/// Keys that another program has are reported, and the others still work.
fn ask_for_hotkeys(config: &Config) -> anyhow::Result<Hotkeys> {
    Hotkeys::new(config, |error| {
        let text = format!("{error}. You can choose other keys in the settings.");
        notify::problem(&config.notifications, "A hotkey does not work", &text);
    })
}

/// The sound that is recorded. Its volume can change at any time.
fn sources(config: &Config) -> (bool, Option<(&str, Vec<u16>)>, bool) {
    let audio = &config.audio;
    let microphone = (audio.microphone_name.as_str(), talk_keys(config));
    let microphone = audio.microphone.then_some(microphone);
    (audio.pc_sound, microphone, audio.voice_chat)
}

fn last_changes(files: &Files) -> [Option<SystemTime>; 2] {
    [&files.config, &files.games].map(|path| fs::metadata(path).and_then(|m| m.modified()).ok())
}
