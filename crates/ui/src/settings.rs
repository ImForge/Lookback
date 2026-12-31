use std::path::PathBuf;

use eframe::{
    App,
    egui::{
        Button, CentralPanel, Color32, ComboBox, Context, DragValue, Frame as Container, Margin,
        Panel, ProgressBar, RichText, ScrollArea, Slider, TextEdit, TextStyle, Ui, Vec2,
    },
};
use lookback_config::{Config, Length};

use crate::keys::{self, Pressed};

const GB: f64 = 1e9;
const RED: Color32 = Color32::from_rgb(220, 70, 60);
const AMBER: Color32 = Color32::from_rgb(215, 145, 30);
const GREEN: Color32 = Color32::from_rgb(50, 150, 90);

/// Name, largest height, frames per second and megabits per second.
const PRESETS: [(&str, u32, u32, u32); 3] = [
    ("Small files", 720, 30, 8),
    ("Balanced", 1080, 60, 20),
    ("High quality", 1440, 60, 40),
];

type Save = Box<dyn FnMut(&Config, bool) -> Result<(), String>>;

/// The settings window and what it shows.
pub struct Settings {
    config: Config,
    start_with_windows: bool,
    /// What was saved last, to know whether there is anything to save.
    saved: (Config, bool),
    /// Where clips go if no folder is chosen.
    default_folder: PathBuf,
    used_bytes: u64,
    save: Save,
    /// Which clip length is waiting for its new keys.
    choosing_keys: Option<usize>,
    result: Option<Result<(), String>>,
}

impl Settings {
    /// `save` gets the new settings, and whether to start with Windows.
    pub fn new(
        config: Config,
        start_with_windows: bool,
        default_folder: PathBuf,
        used_bytes: u64,
        save: impl FnMut(&Config, bool) -> Result<(), String> + 'static,
    ) -> Self {
        Self {
            saved: (config.clone(), start_with_windows),
            config,
            start_with_windows,
            default_folder,
            used_bytes,
            save: Box::new(save),
            choosing_keys: None,
            result: None,
        }
    }

    pub(crate) fn show(&mut self, ui: &mut Ui) {
        Panel::bottom("save").show(ui, |ui| {
            Container::new()
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| self.save_bar(ui));
        });
        CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let margin = Margin::symmetric(14, 0);
                Container::new()
                    .inner_margin(margin)
                    .show(ui, |ui| self.sections(ui));
            });
        });
    }

    fn sections(&mut self, ui: &mut Ui) {
        heading(ui, "Clips");
        self.lengths(ui);

        heading(ui, "Storage");
        self.storage(ui);

        heading(ui, "Video");
        self.video(ui);

        heading(ui, "Sound");
        let audio = &mut self.config.audio;
        ui.checkbox(&mut audio.pc_sound, "Record the PC's sound");
        ui.checkbox(&mut audio.microphone, "Record my microphone");
        note(
            ui,
            "The microphone gets its own sound track, so you can mute it later.",
        );

        heading(ui, "Notifications");
        let notifications = &mut self.config.notifications;
        ui.checkbox(&mut notifications.show, "Show a Windows notification");
        ui.checkbox(&mut notifications.sound, "Play a short sound");
        note(
            ui,
            "Both tell you whether a clip was saved. Windows may hide notifications while you \
             play in full screen.",
        );

        heading(ui, "Windows");
        ui.checkbox(
            &mut self.start_with_windows,
            "Start Lookback when I sign in",
        );
        ui.add_space(12.0);
    }

    fn lengths(&mut self, ui: &mut Ui) {
        if let Some(chosen) = self.choosing_keys {
            match ui.input(keys::pressed) {
                Some(Pressed::Hotkey(keys)) => {
                    self.config.clip.lengths[chosen].hotkey = keys;
                    self.choosing_keys = None;
                }
                Some(Pressed::Cancel) => self.choosing_keys = None,
                None => {}
            }
        }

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
                let choosing = self.choosing_keys == Some(i);
                let text = if choosing {
                    "Press the new keys..."
                } else {
                    &length.hotkey
                };
                let hint = "Click, then press the keys you want. Escape cancels.";
                if ui
                    .add(Button::new(text).selected(choosing))
                    .on_hover_text(hint)
                    .clicked()
                {
                    self.choosing_keys = (!choosing).then_some(i);
                }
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

    fn storage(&mut self, ui: &mut Ui) {
        let storage = &mut self.config.storage;
        let used = self.used_bytes as f64 / GB;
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
                "Favorites, and videos that Lookback did not make, are never deleted. Deleted \
                 clips do not go to the Recycle Bin."
            } else {
                "Off: when storage is full, new clips are not saved and Lookback tells you. \
                 Nothing is ever deleted."
            },
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Folder");
            #[cfg(windows)]
            if ui.button("Choose...").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                storage.folder = folder;
            }
            let mut text = storage.folder.to_string_lossy().into_owned();
            let hint = self.default_folder.to_string_lossy();
            let edit = TextEdit::singleline(&mut text)
                .hint_text(hint)
                .desired_width(f32::INFINITY);
            if ui.add(edit).changed() {
                storage.folder = text.trim().into();
            }
        });
        note(
            ui,
            "Clips you already have stay where they are when you change this.",
        );
    }

    fn video(&mut self, ui: &mut Ui) {
        let seconds = self.config.longest_clip();
        let capture = &mut self.config.capture;
        ui.horizontal(|ui| {
            for (name, height, fps, mbps) in PRESETS {
                let now = (capture.max_height, capture.fps, capture.bitrate_mbps);
                let chosen = now == (height, fps, mbps);
                if ui.selectable_label(chosen, name).clicked() {
                    (capture.max_height, capture.fps, capture.bitrate_mbps) = (height, fps, mbps);
                }
            }
        });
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
                    .clamping(eframe::egui::SliderClamping::Never),
            );
        });
        // Megabits to megabytes.
        let size = u64::from(capture.bitrate_mbps) * seconds / 8;
        note(
            ui,
            &format!(
                "Your longest clip is about {size} MB, and Lookback keeps that much in memory \
                 while it records."
            ),
        );
        ui.checkbox(&mut capture.cursor, "Show the mouse cursor in clips");
    }

    fn save_bar(&mut self, ui: &mut Ui) {
        let changed = self.config != self.saved.0 || self.start_with_windows != self.saved.1;
        let mistake = self.config.check().err();
        ui.horizontal_wrapped(|ui| {
            let button = Button::new("Save");
            if ui
                .add_enabled(changed && mistake.is_none(), button)
                .clicked()
            {
                let result = (self.save)(&self.config, self.start_with_windows);
                if result.is_ok() {
                    self.saved = (self.config.clone(), self.start_with_windows);
                }
                self.result = Some(result);
                return;
            }
            match (mistake, &self.result) {
                (Some(mistake), _) => ui.colored_label(RED, mistake),
                (_, Some(Err(error))) => ui.colored_label(RED, error),
                _ if changed => ui.label("Your changes are not saved yet."),
                (_, Some(Ok(()))) => ui.label("Saved. Lookback uses them right away."),
                _ => ui.label(""),
            };
        });
    }
}

impl App for Settings {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}

fn size_name(height: u32) -> String {
    match height {
        2160 => "4K (2160p)".to_owned(),
        height => format!("{height}p"),
    }
}

/// The sizes that egui starts with are small for reading.
pub(crate) fn set_style(context: &Context) {
    context.all_styles_mut(|style| {
        for (kind, font) in &mut style.text_styles {
            font.size = if *kind == TextStyle::Small {
                12.5
            } else {
                15.0
            };
        }
        style.spacing.item_spacing.y = 6.0;
        style.spacing.button_padding = Vec2::new(8.0, 3.0);
        style.spacing.window_margin = Margin::same(16);
    });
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

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(text).strong().size(17.0));
    ui.add_space(4.0);
}

fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small());
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use eframe::egui::{Key, Modifiers};
    use egui_kittest::{Harness, kittest::Queryable};

    use super::*;

    type Saved = Rc<RefCell<Vec<(Config, bool)>>>;

    fn window(result: Result<(), String>) -> (Harness<'static, Settings>, Saved) {
        let folder = tempfile::tempdir().unwrap();
        let config = Config::load(&folder.path().join("config.toml")).unwrap();
        let saved = Saved::default();
        let settings = Settings::new(config, false, "Videos".into(), 4_500_000_000, {
            let saved = saved.clone();
            move |config, start| {
                saved.borrow_mut().push((config.clone(), start));
                result.clone()
            }
        });
        let harness = Harness::builder()
            .with_size([520.0, 1000.0])
            .build_ui_state(|ui, settings: &mut Settings| settings.show(ui), settings);
        (harness, saved)
    }

    fn click(window: &mut Harness<'static, Settings>, label: &str) {
        window.get_by_label(label).click();
        window.run();
    }

    #[test]
    fn a_new_length_and_new_keys_are_saved() {
        let (mut window, saved) = window(Ok(()));
        click(&mut window, "Save");
        assert!(saved.borrow().is_empty(), "there was nothing to save");

        click(&mut window, "Add another length");
        click(&mut window, "Ctrl+Shift+F10");
        window.key_press_modifiers(Modifiers::ALT, Key::F9);
        window.run();
        click(&mut window, "Start Lookback when I sign in");
        click(&mut window, "Save");

        let (config, start) = saved.borrow()[0].clone();
        assert!(start);
        let lengths: Vec<_> = config
            .clip
            .lengths
            .iter()
            .map(|l| l.hotkey.as_str())
            .collect();
        assert_eq!(lengths, ["Alt+F9", "Ctrl+Shift+F11"]);
        assert_eq!(config.clip.lengths[1].seconds, 60);
        window.get_by_label("Saved. Lookback uses them right away.");
    }

    #[test]
    fn a_preset_sets_size_speed_and_quality() {
        let (mut window, saved) = window(Ok(()));
        click(&mut window, "Small files");
        click(&mut window, "Save");
        let capture = saved.borrow()[0].0.capture.clone();
        assert_eq!(
            (capture.max_height, capture.fps, capture.bitrate_mbps),
            (720, 30, 8)
        );
    }

    #[test]
    fn two_lengths_cannot_share_keys() {
        let (mut window, saved) = window(Ok(()));
        click(&mut window, "Add another length");
        click(&mut window, "Ctrl+Shift+F11");
        window.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::F10);
        window.run();
        window.get_by_label("Ctrl+Shift+F10 is used for two clip lengths");
        click(&mut window, "Save");
        assert!(saved.borrow().is_empty());
    }

    #[test]
    fn a_failed_save_is_shown() {
        let (mut window, _) = window(Err("the disk is gone".to_owned()));
        click(&mut window, "Record my microphone");
        click(&mut window, "Save");
        window.get_by_label("the disk is gone");
    }
}
