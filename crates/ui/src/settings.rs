//! The pages with settings.

use eframe::egui::{
    Button, Checkbox, Color32, ComboBox, DragValue, ProgressBar, RichText, Slider, SliderClamping,
    TextEdit, Ui,
};
use lookback_config::{Config, Length};

use crate::{
    System,
    games::Games,
    keys::{self, Pressed},
    theme::{self, AMBER, GREEN, RED, card, note},
    window::Page,
};

const GB: f64 = 1e9;

/// Name, largest height, frames per second and megabits per second.
const PRESETS: [(&str, u32, u32, u32); 3] = [
    ("Small files", 720, 30, 8),
    ("Balanced", 1080, 60, 20),
    ("High quality", 1440, 60, 40),
];

/// What new keys are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeysFor {
    Length(usize),
    Microphone,
}

pub struct Settings {
    /// What the pages show, which may not be saved yet.
    config: Config,
    saved: Config,
    /// What is waiting for its new keys.
    choosing_keys: Option<KeysFor>,
    games: Games,
    /// Why saving failed.
    error: Option<String>,
}

impl Settings {
    pub fn new(config: Config) -> Self {
        Self {
            saved: config.clone(),
            config,
            choosing_keys: None,
            games: Games::default(),
            error: None,
        }
    }

    /// The settings as they were last saved.
    pub fn in_use(&self) -> &Config {
        &self.saved
    }

    pub fn needs_attention(&self) -> bool {
        self.config != self.saved
    }

    pub fn stop_choosing_keys(&mut self) {
        self.choosing_keys = None;
    }

    /// Returns true when new settings were saved.
    pub fn save_bar(&mut self, ui: &mut Ui, system: &dyn System) -> bool {
        let mistake = self.config.check().err();
        let mut saved = false;
        ui.horizontal_wrapped(|ui| {
            let button = theme::main_button("Save changes");
            if ui.add_enabled(mistake.is_none(), button).clicked() {
                self.error = system.save_settings(&self.config).err();
                if self.error.is_none() {
                    self.saved = self.config.clone();
                    saved = true;
                }
            }
            if ui.button("Undo").clicked() {
                self.config = self.saved.clone();
                self.choosing_keys = None;
                self.error = None;
            }
            match mistake.as_ref().or(self.error.as_ref()) {
                Some(problem) => ui.colored_label(RED, problem),
                None => ui.label("You have changes that are not saved yet."),
            };
        });
        saved
    }

    pub fn page(
        &mut self,
        ui: &mut Ui,
        page: Page,
        system: &dyn System,
        used_bytes: u64,
    ) -> Result<(), String> {
        self.take_keys(ui);
        match page {
            Page::Clips => {}
            Page::Games => return self.games.show(ui, &mut self.config, system),
            Page::Shortcuts => self.shortcuts(ui),
            Page::Video => self.video(ui),
            Page::Sound => self.sound(ui),
            Page::Storage => self.storage(ui, system, used_bytes),
            Page::General => return self.general(ui, system),
        }
        Ok(())
    }

    /// Waits for the keys that the person was asked to press.
    fn take_keys(&mut self, ui: &Ui) {
        let Some(purpose) = self.choosing_keys else {
            return;
        };
        match ui.input(keys::pressed) {
            Some(Pressed::Hotkey(keys)) => {
                let place = match purpose {
                    KeysFor::Length(i) => &mut self.config.clip.lengths[i].hotkey,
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
        card(ui, "Save a clip", |ui| self.lengths(ui));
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
        card(ui, "Microphone", |ui| {
            let audio = &mut self.config.audio;
            let choosing = &mut self.choosing_keys;
            ui.horizontal(|ui| {
                ui.label(if audio.push_to_talk {
                    "Hold to talk"
                } else {
                    "Turn it off and on with"
                });
                optional_keys(
                    ui,
                    choosing,
                    KeysFor::Microphone,
                    &mut audio.microphone_hotkey,
                );
            });
            ui.add_enabled(
                !audio.microphone_hotkey.is_empty(),
                Checkbox::new(
                    &mut audio.push_to_talk,
                    "Only record it while I hold the keys",
                ),
            );
            let text = if audio.microphone {
                "This is only about your clips. Your friends in voice chat still hear you."
            } else {
                "The microphone is not recorded now. You can change that on the Sound page."
            };
            note(ui, text);
        });
    }

    fn lengths(&mut self, ui: &mut Ui) {
        note(
            ui,
            "Each length has its own keys. They work while you play. To change them, click the \
             keys and press new ones.",
        );
        let lengths = &mut self.config.clip.lengths;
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
                keys_button(
                    ui,
                    &mut self.choosing_keys,
                    KeysFor::Length(i),
                    &length.hotkey,
                );
                if removable && ui.button("Remove").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            lengths.remove(i);
            self.choosing_keys = None;
        }
        if ui.button("Add another length").clicked() {
            lengths.push(new_length(lengths));
        }
        note(
            ui,
            "Letters, numbers and arrows need Ctrl or Alt, because a hotkey stops working in \
             every other program.",
        );
    }

    fn video(&mut self, ui: &mut Ui) {
        card(ui, "Quality", |ui| self.quality(ui));
        card(ui, "Memory", |ui| self.memory(ui));
    }

    fn quality(&mut self, ui: &mut Ui) {
        let capture = &mut self.config.capture;
        ui.horizontal(|ui| {
            for (name, height, fps, mbps) in PRESETS {
                let now = (capture.max_height, capture.fps, capture.bitrate_mbps);
                let chosen = now == (height, fps, mbps);
                if ui.add(Button::new(name).selected(chosen)).clicked() {
                    (capture.max_height, capture.fps, capture.bitrate_mbps) = (height, fps, mbps);
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = ui.label("Largest size");
            ComboBox::from_id_salt("size")
                .selected_text(size_name(capture.max_height))
                .show_ui(ui, |ui| {
                    for height in [720, 1080, 1440, 2160] {
                        ui.selectable_value(&mut capture.max_height, height, size_name(height));
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("Frames per second");
            ComboBox::from_id_salt("fps")
                .selected_text(capture.fps.to_string())
                .show_ui(ui, |ui| {
                    for fps in [30, 60, 90, 120] {
                        ui.selectable_value(&mut capture.fps, fps, fps.to_string());
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            ui.label("Quality");
            ui.add(
                Slider::new(&mut capture.bitrate_mbps, 5..=100)
                    .text("megabits per second")
                    // A higher number typed into the file is kept.
                    .clamping(SliderClamping::Never),
            );
        });
        ui.checkbox(&mut capture.cursor, "Show the mouse cursor in clips");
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

    fn sound(&mut self, ui: &mut Ui) {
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
                "It gets its own sound track, so you can mute it later in a video editor.",
            );
            if audio.microphone {
                ui.horizontal(|ui| {
                    let label = ui.label("Microphone volume");
                    ui.add(
                        Slider::new(&mut audio.microphone_volume, 0..=400)
                            .suffix(" %")
                            .clamping(SliderClamping::Never),
                    )
                    .labelled_by(label.id);
                });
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
        let storage = &mut self.config.storage;
        card(ui, "Space for clips", |ui| {
            let used = used_bytes as f64 / GB;
            let max = storage.max_storage_gb;
            let part = if max > 0.0 { used / max } else { 1.0 };
            let colour = if part >= 1.0 {
                RED
            } else if part * 100.0 >= f64::from(storage.warn_at_percent) {
                AMBER
            } else {
                GREEN
            };
            // With one decimal, a small limit would look full too early.
            let decimals = if max < 1.0 { 2 } else { 1 };
            let text = format!("{used:.decimals$} of {max:.decimals$} GB used");
            ui.add(
                ProgressBar::new(part.min(1.0) as f32)
                    .fill(colour)
                    .text(RichText::new(text).color(Color32::WHITE)),
            );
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

    fn general(&mut self, ui: &mut Ui, system: &dyn System) -> Result<(), String> {
        let mut result = Ok(());
        card(ui, "Start", |ui| {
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
        card(ui, "Help", |ui| {
            note(
                ui,
                "If something goes wrong, the logs explain what happened. They stay on this PC.",
            );
            if ui.button("Open log folder").clicked() {
                result = system.open(&system.logs_folder());
            }
            note(ui, concat!("Lookback ", env!("CARGO_PKG_VERSION")));
        });
        result
    }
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
