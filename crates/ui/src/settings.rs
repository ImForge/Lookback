//! The pages with settings.

use std::time::Duration;

use eframe::egui::{
    Align2, Area, Button, CollapsingHeader, ComboBox, DragValue, Frame, Id, Order, RichText, Role,
    Slider, SliderClamping, TextEdit, Ui, WidgetInfo,
};
use lookback_config::{Audio, Capture, Config, Length, Profile};

use crate::{
    System,
    games::Games,
    keys::{self, Pressed},
    theme::{self, AMBER, GREEN, RED, card, note},
    updates::Updates,
    window::Page,
};

/// Name, largest height, frames per second and megabits per second.
const PRESETS: [(&str, u32, u32, u32); 3] = [
    ("Small files", 720, 30, 8),
    ("Balanced", 1080, 60, 20),
    ("High quality", 1440, 60, 40),
];

/// How long settings stay the same before they are saved, in seconds.
const SAVE_AFTER: f64 = 0.4;

/// How long to show that they were.
const SHOW_SAVED: f64 = 6.0;

/// What new keys are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeysFor {
    /// The place of a clip length, for all games or for one profile.
    Length(Option<usize>, usize),
    Session,
    Microphone,
    /// The place in the list of keys to talk with. One past its end adds one.
    Talk(usize),
}

pub struct Settings {
    /// What the pages show, which may not be saved yet.
    config: Config,
    saved: Config,
    /// What is waiting for its new keys.
    choosing_keys: Option<KeysFor>,
    games: Games,
    /// Changes that are not saved yet, and since when they are like this.
    changing: Option<(Config, f64)>,
    /// The settings before they were last saved, and when that was.
    before: Option<(Config, f64)>,
    /// Why saving failed.
    error: Option<String>,
    /// Whether the person tries their microphone, and how loud it is.
    trying: Option<f32>,
}

impl Settings {
    pub fn new(config: Config) -> Self {
        Self {
            saved: config.clone(),
            config,
            choosing_keys: None,
            games: Games::default(),
            changing: None,
            before: None,
            error: None,
            trying: None,
        }
    }

    /// Takes over what changed in the file, and keeps what the person changed
    /// here but did not save yet.
    pub fn follow(&mut self, file: Config) {
        if file != self.saved {
            self.config = self.config.on_top_of(&self.saved, &file);
            self.saved = file;
            self.choosing_keys = None;
        }
    }

    /// The settings as they were last saved.
    pub fn in_use(&self) -> &Config {
        &self.saved
    }

    /// Call this when another page opens.
    pub fn leave_page(&mut self, system: &dyn System) {
        self.choosing_keys = None;
        if self.trying.take().is_some() {
            system.stop_listening();
        }
    }

    /// Saves what the person changed, as soon as they are done with it. Returns
    /// true when new settings were saved.
    pub fn save(&mut self, ui: &Ui, system: &dyn System) -> bool {
        let now = ui.input(|input| input.time);
        if self.config == self.saved {
            self.changing = None;
            return false;
        }
        // Not in the middle of moving a slider or typing.
        let busy = ui.ctx().egui_is_using_pointer() || ui.ctx().egui_wants_keyboard_input();
        let settled = match &self.changing {
            Some((config, since)) if *config == self.config && !busy => now - since >= SAVE_AFTER,
            same => {
                if same
                    .as_ref()
                    .is_none_or(|(config, _)| *config != self.config)
                {
                    self.error = None;
                }
                self.changing = Some((self.config.clone(), now));
                false
            }
        };
        if !settled {
            ui.request_repaint_after(Duration::from_secs_f64(SAVE_AFTER));
            return false;
        }
        // A failure is shown until the person changes something or tries again.
        self.error.is_none() && self.save_now(system, now)
    }

    /// Saves without waiting, for when the window closes.
    pub fn finish(&mut self, system: &dyn System) {
        if self.config != self.saved {
            self.save_now(system, 0.0);
        }
    }

    fn save_now(&mut self, system: &dyn System, now: f64) -> bool {
        let checked = self.config.check().map_err(|error| error.to_string());
        self.error = checked
            .and_then(|()| system.save_settings(&self.config))
            .err();
        if self.error.is_some() {
            return false;
        }
        let before = std::mem::replace(&mut self.saved, self.config.clone());
        self.before = Some((before, now));
        true
    }

    /// Says in a corner that changes were saved, or why not.
    pub fn show_saved(&mut self, ui: &Ui) {
        let now = ui.input(|input| input.time);
        if self.error.is_none()
            && self
                .before
                .as_ref()
                .is_none_or(|(_, at)| now - at > SHOW_SAVED)
        {
            self.before = None;
            return;
        }
        let corner = Area::new(Id::unique("saved")).anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0]);
        corner.order(Order::Foreground).show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| match &self.error {
                    Some(error) => {
                        ui.colored_label(RED, format!("Not saved: {error}"));
                        if ui.button("Undo").clicked() {
                            self.config = self.saved.clone();
                            self.choosing_keys = None;
                            self.error = None;
                        } else if ui.button("Try again").clicked() {
                            self.error = None;
                        }
                    }
                    None => {
                        ui.colored_label(GREEN, "Saved");
                        if ui.button("Undo").clicked()
                            && let Some((before, _)) = self.before.take()
                        {
                            self.config = before;
                            self.choosing_keys = None;
                        }
                    }
                });
            });
        });
        ui.request_repaint_after(Duration::from_secs(1));
    }

    pub fn page(
        &mut self,
        ui: &mut Ui,
        page: Page,
        system: &dyn System,
        used_bytes: u64,
        updates: &mut Updates,
    ) -> Result<(), String> {
        self.take_keys(ui);
        match page {
            Page::Clips => {}
            Page::Games => {
                self.games.show(ui, &mut self.config, system)?;
                self.profiles(ui, system);
            }
            Page::Shortcuts => self.shortcuts(ui),
            Page::Video => self.video(ui),
            Page::Sound => self.sound(ui, system),
            Page::Storage => self.storage(ui, system, used_bytes),
            Page::General => return self.general(ui, system, updates),
        }
        Ok(())
    }

    /// Waits for the keys that the person was asked to press.
    fn take_keys(&mut self, ui: &Ui) {
        let Some(purpose) = self.choosing_keys else {
            return;
        };
        let pressed = match purpose {
            KeysFor::Talk(_) => ui.input(keys::pressed_to_talk),
            _ => ui.input(keys::pressed),
        };
        match pressed {
            Some(Pressed::Hotkey(keys)) => {
                let place = match purpose {
                    KeysFor::Talk(i) => {
                        let list = &mut self.config.audio.talk_keys;
                        self.choosing_keys = None;
                        if list.contains(&keys) {
                            return;
                        }
                        if i == list.len() {
                            list.push(String::new());
                        }
                        &mut list[i]
                    }
                    KeysFor::Length(None, i) => &mut self.config.clip.lengths[i].hotkey,
                    KeysFor::Length(Some(profile), i) => {
                        &mut self.config.games.profiles[profile].lengths[i].hotkey
                    }
                    KeysFor::Session => &mut self.config.session.hotkey,
                    KeysFor::Microphone => &mut self.config.audio.microphone_hotkey,
                };
                *place = keys;
                self.choosing_keys = None;
            }
            Some(Pressed::Cancel) => self.choosing_keys = None,
            None => {}
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui) {
        card(ui, "Save a clip", |ui| {
            note(
                ui,
                "Each length has its own keys. They work while you play. To change them, click \
                 the keys and press new ones.",
            );
            let lengths = &mut self.config.clip.lengths;
            edit_lengths(ui, &mut self.choosing_keys, None, lengths);
            note(
                ui,
                "Letters, numbers and arrows need Ctrl or Alt, because a hotkey stops working in \
                 every other program.",
            );
        });
        card(ui, "Moments that are not over yet", |ui| {
            let after = &mut self.config.clip.seconds_after;
            ui.horizontal(|ui| {
                ui.label("After you press the keys, keep recording for");
                ui.add(DragValue::new(after).range(0..=60).suffix(" seconds"));
            });
            let text = match *after {
                0 => "Clips end at the moment you press the keys.".to_owned(),
                after => {
                    let longest = self.config.longest_clip();
                    let after = after.min(longest.saturating_sub(1));
                    format!(
                        "Clips do not get longer. One of {longest} seconds has {} from before \
                         the keys, and {after} from after.",
                        longest - after
                    )
                }
            };
            note(ui, &text);
        });
        card(ui, "Record everything", |ui| {
            let gb_per_hour = f64::from(self.config.capture.bitrate_mbps) * 0.45;
            let session = &mut self.config.session;
            ui.horizontal(|ui| {
                ui.label("Start and stop with");
                optional_keys(
                    ui,
                    &mut self.choosing_keys,
                    KeysFor::Session,
                    &mut session.hotkey,
                );
            });
            ui.checkbox(
                &mut session.automatic,
                "Record every game like this, from start to end",
            );
            note(
                ui,
                &format!(
                    "A session goes to the disk while you play, about {gb_per_hour:.0} GB for an \
                     hour with your quality. It stops when the space for clips is full. You can \
                     still save clips meanwhile. The menu of the icon next to the clock can start \
                     it too."
                ),
            );
        });
        card(ui, "Microphone", |ui| {
            let audio = &mut self.config.audio;
            let choosing = &mut self.choosing_keys;
            ui.horizontal(|ui| {
                ui.label("Turn it off and on with");
                optional_keys(
                    ui,
                    choosing,
                    KeysFor::Microphone,
                    &mut audio.microphone_hotkey,
                );
            });
            let text = if audio.microphone {
                "This is only about your clips. Your friends in voice chat still hear you."
            } else {
                "The microphone is not recorded now. You can change that on the Sound page."
            };
            note(ui, text);
        });
    }

    fn profiles(&mut self, ui: &mut Ui, system: &dyn System) {
        card(ui, "Settings for one game", |ui| {
            note(
                ui,
                "A game can have its own quality, clip lengths and keys. They replace the general \
                 ones while Lookback records that game.",
            );
            let max_memory = u64::from(self.config.capture.max_memory_mb);
            let profiles = &mut self.config.games.profiles;
            let mut remove = None;
            for (i, profile) in profiles.iter_mut().enumerate() {
                let title = RichText::new(&profile.game).strong();
                CollapsingHeader::new(title)
                    .id_salt(("profile", &profile.game))
                    .default_open(true)
                    .show(ui, |ui| {
                        let lengths = &mut profile.lengths;
                        edit_lengths(ui, &mut self.choosing_keys, Some(i), lengths);
                        edit_quality(
                            ui,
                            &mut profile.max_height,
                            &mut profile.fps,
                            &mut profile.bitrate_mbps,
                        );
                        let longest = profile.lengths.iter().map(|l| l.seconds).max();
                        let needed =
                            u64::from(profile.bitrate_mbps) * longest.unwrap_or_default() / 8;
                        if needed > max_memory {
                            let text = format!(
                                "This needs about {needed} MB of memory, but Lookback may use \
                                 {max_memory} MB. Clips get shorter, unless you allow more on \
                                 the page \"Video and memory\"."
                            );
                            ui.colored_label(AMBER, text);
                        }
                        let text = format!("Use the general settings for {}", profile.game);
                        if ui.button(text).clicked() {
                            remove = Some(i);
                        }
                    });
            }
            if let Some(i) = remove {
                profiles.remove(i);
                self.choosing_keys = None;
            }
            let mut chosen = None;
            let list = ComboBox::from_id_salt("new profile")
                .selected_text("Add a game...")
                .show_ui(ui, |ui| {
                    for game in system.game_names() {
                        let has = |p: &Profile| p.game.eq_ignore_ascii_case(&game);
                        if !self.config.games.profiles.iter().any(has)
                            && ui.selectable_label(false, &game).clicked()
                        {
                            chosen = Some(game);
                        }
                    }
                });
            list.response.widget_info(|| {
                WidgetInfo::labeled(Role::ComboBox, true, "Add settings for a game")
            });
            if let Some(game) = chosen {
                self.config.add_profile(&game);
            }
        });
    }

    fn video(&mut self, ui: &mut Ui) {
        card(ui, "Quality", |ui| {
            let capture = &mut self.config.capture;
            let Capture {
                max_height,
                fps,
                bitrate_mbps,
                ..
            } = capture;
            edit_quality(ui, max_height, fps, bitrate_mbps);
            ui.checkbox(&mut capture.cursor, "Show the mouse cursor in clips");
        });
        card(ui, "Memory", |ui| self.memory(ui));
    }

    fn memory(&mut self, ui: &mut Ui) {
        note(
            ui,
            "While you play, the last moments are kept in memory (RAM). Nothing is written to \
             the disk until you save a clip.",
        );
        let needed = self.config.memory_needed_mb();
        let seconds = self.config.longest_clip();
        let capture = &mut self.config.capture;
        ui.horizontal(|ui| {
            ui.label("Use at most");
            ui.add(
                Slider::new(&mut capture.max_memory_mb, 20..=4000)
                    .logarithmic(true)
                    .text("MB")
                    .clamping(SliderClamping::Never),
            );
        });
        let max = u64::from(capture.max_memory_mb);
        if needed <= max {
            ui.colored_label(
                GREEN,
                format!("Your longest clip, {seconds} seconds, needs about {needed} MB. It fits."),
            );
        } else {
            let fits = max * 8 / u64::from(capture.bitrate_mbps.max(1));
            ui.colored_label(
                AMBER,
                format!(
                    "Your longest clip, {seconds} seconds, needs about {needed} MB. With this \
                     limit, clips stop at about {fits} seconds."
                ),
            );
        }
        note(
            ui,
            "Lookback itself needs about 50 MB more while it records.",
        );
    }

    fn sound(&mut self, ui: &mut Ui, system: &dyn System) {
        let audio = &mut self.config.audio;
        card(ui, "What to record", |ui| {
            ui.checkbox(&mut audio.pc_sound, "Record the PC's sound");
            note(
                ui,
                "Everything that you hear: the game, and also music or voice chat.",
            );
            ui.checkbox(&mut audio.microphone, "Record my microphone");
            note(
                ui,
                "Everyone who gets a clip hears it. It also gets a sound track of its own, so you can \
                 mute it later in a video editor.",
            );
            if audio.microphone {
                choose_microphone(ui, &mut audio.microphone_name, system);
                ui.horizontal(|ui| {
                    let label = ui.label("Microphone volume");
                    ui.add(
                        Slider::new(&mut audio.microphone_volume, 0..=400)
                            .suffix(" %")
                            .clamping(SliderClamping::Never),
                    )
                    .labelled_by(label.id);
                });
                try_microphone(ui, &mut self.trying, audio, system);
                choose_when(ui, &mut self.choosing_keys, audio);
            } else if self.trying.take().is_some() {
                system.stop_listening();
            }
            ui.checkbox(&mut audio.voice_chat, "Keep voice chat apart");
            note(
                ui,
                "Adds two sound tracks: one with only voice chat, and one with everything else. \
                 In a video editor you can then use the game without your friends, or the other \
                 way around. Works with Discord, TeamSpeak, Mumble and others.",
            );
        });
    }

    fn storage(&mut self, ui: &mut Ui, system: &dyn System, used_bytes: u64) {
        card(ui, "Space for clips", |ui| {
            ui.label(theme::space_text(&self.config, used_bytes));
            theme::space_bar(ui, &self.config, used_bytes);
            ui.add_space(4.0);
            let storage = &mut self.config.storage;
            ui.horizontal(|ui| {
                ui.label("Clips may use up to");
                ui.add(
                    DragValue::new(&mut storage.max_storage_gb)
                        .range(0.1..=100_000.0)
                        .speed(0.1)
                        .max_decimals(1)
                        .suffix(" GB"),
                );
            });
            ui.add_space(4.0);
            ui.checkbox(
                &mut storage.overwrite_oldest,
                "Delete my oldest clips when storage is full",
            );
            note(
                ui,
                if storage.overwrite_oldest {
                    "Favorites, and videos that Lookback did not make, are never deleted. \
                     Deleted clips do not go to the Recycle Bin."
                } else {
                    "Off: when storage is full, new clips are not saved and Lookback tells you. \
                     Nothing is ever deleted."
                },
            );
        });
        let storage = &mut self.config.storage;
        card(ui, "Folder", |ui| {
            ui.horizontal(|ui| {
                if ui.button("Choose...").clicked()
                    && let Some(folder) = system.choose_folder()
                {
                    storage.folder = folder;
                }
                let mut text = storage.folder.to_string_lossy().into_owned();
                let hint = Config::default_clips_folder().unwrap_or_default();
                let edit = TextEdit::singleline(&mut text)
                    .hint_text(hint.to_string_lossy())
                    .desired_width(f32::INFINITY);
                if ui.add(edit).changed() {
                    storage.folder = text.trim().into();
                }
            });
            note(
                ui,
                "Clips you already have stay where they are when you change this.",
            );
        });
    }

    fn general(
        &mut self,
        ui: &mut Ui,
        system: &dyn System,
        updates: &mut Updates,
    ) -> Result<(), String> {
        let mut result = Ok(());
        card(ui, "Start", |ui| {
            if !system.can_start_with_windows() {
                note(
                    ui,
                    "This copy keeps its settings in a place of its own, so it does not start \
                     with Windows.",
                );
                return;
            }
            ui.checkbox(
                &mut self.config.general.start_with_windows,
                "Start Lookback when I sign in to Windows",
            );
            note(
                ui,
                "It then waits quietly next to the clock. This window stays closed.",
            );
        });
        card(ui, "When a clip is saved", |ui| {
            let notifications = &mut self.config.notifications;
            ui.checkbox(&mut notifications.show, "Show a Windows notification");
            ui.checkbox(&mut notifications.sound, "Play a short sound");
            note(
                ui,
                "You also get these when a clip could not be saved. Windows may hide \
                 notifications while you play in full screen.",
            );
        });
        card(ui, "New versions", |ui| {
            let automatic = &mut self.config.general.look_for_updates;
            result = updates.show(ui, automatic, system);
        });
        card(ui, "Help", |ui| {
            note(
                ui,
                "If something goes wrong, the logs explain what happened. They stay on this PC.",
            );
            if ui.button("Open log folder").clicked() {
                result = system.open(&system.logs_folder());
            }
        });
        result
    }
}

fn choose_microphone(ui: &mut Ui, name: &mut String, system: &dyn System) {
    const DEFAULT: &str = "The one that Windows uses";
    ui.horizontal(|ui| {
        let label = ui.label("Microphone");
        let chosen = if name.is_empty() {
            DEFAULT.to_owned()
        } else {
            name.clone()
        };
        ComboBox::from_id_salt("microphone")
            .width(300.0)
            .truncate()
            .selected_text(chosen)
            .show_ui(ui, |ui| {
                ui.selectable_value(name, String::new(), DEFAULT);
                for microphone in system.microphones() {
                    ui.selectable_value(name, microphone.clone(), microphone);
                }
            })
            .response
            .labelled_by(label.id);
    });
}

/// Whether the microphone is always recorded, or only with a key.
fn choose_when(ui: &mut Ui, choosing: &mut Option<KeysFor>, audio: &mut Audio) {
    ui.add_space(4.0);
    ui.radio_value(&mut audio.push_to_talk, false, "Record it all the time");
    ui.radio_value(
        &mut audio.push_to_talk,
        true,
        "Record it only while I hold my talk key",
    );
    if !audio.push_to_talk {
        return;
    }
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        ui.label("My talk keys");
        let removable = audio.talk_keys.len() > 1;
        for (i, key) in audio.talk_keys.iter().enumerate() {
            keys_button(ui, choosing, KeysFor::Talk(i), key);
            if removable && ui.small_button("Remove").clicked() {
                remove = Some(i);
            }
        }
        let next = KeysFor::Talk(audio.talk_keys.len());
        if *choosing == Some(next) {
            keys_button(ui, choosing, next, "");
        } else if ui.button("Add another key").clicked() {
            *choosing = Some(next);
        }
    });
    if let Some(i) = remove {
        audio.talk_keys.remove(i);
        *choosing = None;
    }
    note(
        ui,
        "Choose the same keys as in your game. They keep working there: Lookback only looks \
         whether you hold them. Mouse buttons work too.",
    );
}

/// A button to see whether the microphone hears anything.
fn try_microphone(ui: &mut Ui, trying: &mut Option<f32>, audio: &Audio, system: &dyn System) {
    ui.horizontal(|ui| {
        let Some(shown) = trying else {
            if ui.button("Try my microphone").clicked() {
                *trying = Some(0.0);
            }
            return;
        };
        if ui.button("Stop").clicked() {
            *trying = None;
            system.stop_listening();
            return;
        }
        match system.listen(&audio.microphone_name) {
            Ok(loudness) => {
                let loudness = loudness * audio.microphone_volume as f32 / 100.0;
                // Up at once, and slowly down again, so that it can be read.
                let time = ui.input(|input| input.stable_dt).min(0.1);
                *shown = loudness.min(1.0).max(*shown - time);
                theme::level_bar(ui, *shown);
            }
            Err(error) => {
                ui.colored_label(RED, format!("This microphone does not work: {error}"));
            }
        }
        ui.request_repaint_after(Duration::from_millis(33));
    });
    if trying.is_some() {
        note(
            ui,
            "Say something. The bar moves when Lookback hears you. This is not recorded.",
        );
    }
}

/// Clip lengths, for all games or for the profile at that place.
fn edit_lengths(
    ui: &mut Ui,
    choosing: &mut Option<KeysFor>,
    profile: Option<usize>,
    lengths: &mut Vec<Length>,
) {
    let removable = lengths.len() > 1;
    let mut remove = None;
    for (i, length) in lengths.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label("Save the last");
            ui.add(
                DragValue::new(&mut length.seconds)
                    .range(1..=600)
                    .suffix(" seconds"),
            );
            ui.label("with");
            keys_button(ui, choosing, KeysFor::Length(profile, i), &length.hotkey);
            if removable && ui.button("Remove").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        lengths.remove(i);
        *choosing = None;
    }
    if ui.button("Add another length").clicked() {
        lengths.push(new_length(lengths));
    }
}

fn edit_quality(ui: &mut Ui, max_height: &mut u32, fps: &mut u32, mbps: &mut u32) {
    ui.horizontal(|ui| {
        for (name, preset_height, preset_fps, preset_mbps) in PRESETS {
            let preset = (preset_height, preset_fps, preset_mbps);
            let chosen = (*max_height, *fps, *mbps) == preset;
            if ui.add(Button::new(name).selected(chosen)).clicked() {
                (*max_height, *fps, *mbps) = preset;
            }
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let label = ui.label("Largest size");
        ComboBox::from_id_salt("size")
            .selected_text(size_name(*max_height))
            .show_ui(ui, |ui| {
                for height in [720, 1080, 1440, 2160] {
                    ui.selectable_value(max_height, height, size_name(height));
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.horizontal(|ui| {
        let label = ui.label("Frames per second");
        ComboBox::from_id_salt("fps")
            .selected_text(fps.to_string())
            .show_ui(ui, |ui| {
                for choice in [30, 60, 90, 120] {
                    ui.selectable_value(fps, choice, choice.to_string());
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.horizontal(|ui| {
        ui.label("Quality");
        ui.add(
            Slider::new(mbps, 5..=100)
                .text("megabits per second")
                // A higher number typed into the file is kept.
                .clamping(SliderClamping::Never),
        );
    });
}

/// Shows the keys, and starts to wait for new ones on a click.
fn keys_button(ui: &mut Ui, choosing: &mut Option<KeysFor>, purpose: KeysFor, keys: &str) {
    let now = *choosing == Some(purpose);
    let text = match keys {
        _ if now => "Press the new keys...",
        "" => "Choose keys",
        keys => keys,
    };
    let hint = "Click, then press the keys you want. Escape cancels.";
    if ui
        .add(Button::new(RichText::new(text).strong()).selected(now))
        .on_hover_text(hint)
        .clicked()
    {
        *choosing = (!now).then_some(purpose);
    }
}

/// The same for keys that may be left out.
fn optional_keys(ui: &mut Ui, choosing: &mut Option<KeysFor>, purpose: KeysFor, keys: &mut String) {
    keys_button(ui, choosing, purpose, keys);
    if !keys.is_empty() && ui.button("No keys").clicked() {
        keys.clear();
        *choosing = None;
    }
}

fn size_name(height: u32) -> String {
    match height {
        2160 => "4K (2160p)".to_owned(),
        height => format!("{height}p"),
    }
}

/// Twice as long as the longest, on the first keys that are free.
fn new_length(lengths: &[Length]) -> Length {
    let longest = lengths.iter().map(|l| l.seconds).max().unwrap_or(15);
    let hotkey = (1..=12)
        .rev()
        .map(|n| format!("Ctrl+Shift+F{n}"))
        // Windows keeps F12 for debuggers.
        .filter(|keys| !keys.ends_with("F12"))
        .find(|keys| !lengths.iter().any(|l| l.hotkey.eq_ignore_ascii_case(keys)))
        .unwrap_or_default();
    Length {
        seconds: (longest * 2).min(600),
        hotkey,
    }
}
