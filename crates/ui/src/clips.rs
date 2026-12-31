//! The page with saved clips.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use eframe::egui::{
    Align, Align2, Button, Color32, ColorImage, ComboBox, Context, CornerRadius, FontId, Id, Image,
    Label, Layout, Popup, Rect, Response, RichText, Role, ScrollArea, Sense, Shape, Stroke,
    StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo, vec2,
};
use lookback_config::{Cloud, Config};
use lookback_storage::{Clip, size_text};

use crate::{
    Picture, System, Uploads, cloud,
    cut::Cut,
    export::Export,
    settings::Settings,
    theme::{self, AMBER, CARD, FAINT, LINE},
};

/// Cards are at least this wide.
const CARD_WIDTH: f32 = 230.0;
const GAP: f32 = 14.0;
/// The room for text below a picture.
const TEXT_HEIGHT: f32 = 60.0;

pub struct Clips {
    /// Newest first.
    clips: Vec<Clip>,
    /// Why the folder could not be read.
    error: Option<String>,
    search: String,
    /// Show only this game.
    game: Option<String>,
    only_favorites: bool,
    pictures: Pictures,
    renaming: Option<Renaming>,
    cut: Option<Cut>,
    export: Option<Export>,
    uploads: Uploads,
}

struct Renaming {
    path: PathBuf,
    name: String,
    just_opened: bool,
}

/// Something to do with a clip after drawing.
enum Action {
    Play,
    ShowInFolder,
    Favorite(bool),
    AskForName,
    KeepHere,
    Cut,
    Export,
    Delete,
}

impl Clips {
    pub fn new(thumbnailer: fn(&Path) -> Option<Picture>) -> Self {
        Self {
            clips: Vec::new(),
            error: None,
            search: String::new(),
            game: None,
            only_favorites: false,
            pictures: Pictures::new(thumbnailer),
            renaming: None,
            cut: None,
            export: None,
            uploads: Uploads::default(),
        }
    }

    pub fn load(&mut self, system: &dyn System, config: &Config) {
        self.uploads = system.uploads();
        let clips = system
            .library(config)
            .and_then(|library| library.clips().map_err(|error| error.to_string()));
        match clips {
            Ok(mut clips) => {
                clips.reverse();
                self.clips = clips;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn used_bytes(&self) -> u64 {
        self.clips.iter().map(|clip| clip.bytes).sum()
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        system: &dyn System,
        settings: &Settings,
    ) -> Result<(), String> {
        let config = settings.in_use();
        self.pictures.receive(ui.ctx());

        let mut result = Ok(());
        ui.horizontal(|ui| {
            ui.heading("Clips");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(14.0);
                if ui.button("Open folder").clicked() {
                    result = system
                        .library(config)
                        .and_then(|library| system.open(library.folder()));
                }
            });
        });
        if let Some(error) = &self.error {
            ui.colored_label(theme::RED, error);
        }
        if let Some(cloud) = config.storage.save_to.cloud() {
            result = result.and(cloud::banner(ui, cloud, system));
            ui.add_space(4.0);
        }
        if self.clips.is_empty() {
            welcome(ui, config);
            return result;
        }
        keys_to_save(ui, config);
        ui.add_space(6.0);
        self.filters(ui);
        ui.add_space(8.0);

        let shown: Vec<usize> = (0..self.clips.len())
            .filter(|&i| self.matches(&self.clips[i]))
            .collect();
        if shown.is_empty() {
            ui.label("No clip matches.");
        }

        let mut action = None;
        let columns = ((ui.available_width() + GAP) / (CARD_WIDTH + GAP)).max(1.0) as usize;
        // Leave room for the scroll bar.
        let width = (ui.available_width() - 14.0 + GAP) / columns as f32 - GAP;
        let size = vec2(width, width * 9.0 / 16.0 + TEXT_HEIGHT);
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            size.y,
            shown.len().div_ceil(columns),
            |ui, rows| {
                for row in rows {
                    ui.horizontal(|ui| {
                        for &i in shown.iter().skip(row * columns).take(columns) {
                            let clip = &self.clips[i];
                            let picture = self.pictures.get(clip);
                            if let Some(asked) = card(ui, clip, picture, size, &self.uploads) {
                                action = Some((i, asked));
                            }
                        }
                    });
                }
            },
        );
        if let Some((i, action)) = action {
            result = result.and(self.act(i, action, system, config));
        }
        if let Some(cut) = &mut self.cut
            && let Some(done) = cut.show(ui.ctx(), system, config)
        {
            self.cut = None;
            self.load(system, config);
            result = result.and(done);
        }
        if let Some(export) = &mut self.export
            && let Some(done) = export.show(ui.ctx(), system, config)
        {
            self.export = None;
            self.load(system, config);
            result = result.and(done);
        }
        result.and(self.ask_for_name(ui.ctx(), system, config))
    }

    fn filters(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let search = TextEdit::singleline(&mut self.search)
                .hint_text("Search for a name or game")
                .margin(vec2(12.0, 7.0))
                .desired_width(220.0);
            ui.add(search)
                .widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Search"));

            let mut games: Vec<String> = self.clips.iter().map(game).collect();
            games.sort();
            games.dedup();
            let selected = self.game.as_deref().unwrap_or("All games").to_owned();
            let list = ComboBox::from_id_salt("game")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.game, None, "All games");
                    for game in games {
                        ui.selectable_value(&mut self.game, Some(game.clone()), game);
                    }
                });
            list.response
                .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "Game"));
            let favorites = Button::new("Favorites").selected(self.only_favorites);
            if ui.add(favorites).clicked() {
                self.only_favorites = !self.only_favorites;
            }
            let count = match self.clips.len() {
                1 => "1 clip".to_owned(),
                count => format!("{count} clips"),
            };
            theme::note(ui, &count);
        });
    }

    fn matches(&self, clip: &Clip) -> bool {
        let search = self.search.trim().to_lowercase();
        let found = search.is_empty()
            || name(clip).to_lowercase().contains(&search)
            || game(clip).to_lowercase().contains(&search);
        found
            && self
                .game
                .as_ref()
                .is_none_or(|wanted| *wanted == game(clip))
            && (!self.only_favorites || is_favorite(clip))
    }

    fn act(
        &mut self,
        i: usize,
        action: Action,
        system: &dyn System,
        config: &Config,
    ) -> Result<(), String> {
        let clip = &mut self.clips[i];
        match action {
            Action::Play => system.open(&clip.path),
            Action::ShowInFolder => system.show_in_folder(&clip.path),
            Action::Favorite(favorite) => system
                .library(config)?
                .set_favorite(clip, favorite)
                .map_err(|error| error.to_string()),
            Action::KeepHere => system
                .library(config)?
                .keep_here(clip)
                .map_err(|error| error.to_string()),
            Action::AskForName => {
                self.renaming = Some(Renaming {
                    path: clip.path.clone(),
                    name: name(clip),
                    just_opened: true,
                });
                Ok(())
            }
            Action::Cut => {
                self.cut = Some(Cut::new(clip, system.frame_maker())?);
                Ok(())
            }
            Action::Export => {
                self.export = Some(Export::new(clip));
                Ok(())
            }
            Action::Delete => {
                let result = system.move_to_recycle_bin(&clip.files());
                self.load(system, config);
                result
            }
        }
    }

    fn ask_for_name(
        &mut self,
        context: &Context,
        system: &dyn System,
        config: &Config,
    ) -> Result<(), String> {
        let Some(renaming) = &mut self.renaming else {
            return Ok(());
        };
        let mut save = false;
        let mut cancel = false;
        let modal = theme::modal("rename").show(context, |ui| {
            ui.set_width(340.0);
            let label = ui.label(theme::title("New name", 18.0));
            let edit = TextEdit::singleline(&mut renaming.name).desired_width(f32::INFINITY);
            let edit = ui.add(edit).labelled_by(label.id);
            if renaming.just_opened {
                edit.request_focus();
                renaming.just_opened = false;
            }
            save = edit.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
            ui.horizontal(|ui| {
                let valid = !renaming.name.trim().is_empty();
                save |= ui
                    .add_enabled(valid, theme::main_button("Save name"))
                    .clicked();
                save &= valid;
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            let renaming = self.renaming.take().expect("the box is open");
            // The list may have changed while the box was open.
            let clip = self.clips.iter_mut().find(|c| c.path == renaming.path);
            let clip = clip.ok_or("The clip is gone.")?;
            return system
                .library(config)?
                .rename(clip, &renaming.name)
                .map_err(|error| error.to_string());
        }
        if cancel || modal.should_close() {
            self.renaming = None;
        }
        Ok(())
    }
}

/// Reminds of the keys, for people who do not remember them.
fn keys_to_save(ui: &mut Ui, config: &Config) {
    ui.horizontal_wrapped(|ui| {
        for length in &config.clip.lengths {
            theme::keys(ui, &length.hotkey, Sense::hover(), false);
            ui.label(RichText::new(format!("saves the last {} s", length.seconds)).color(FAINT));
            ui.add_space(12.0);
        }
    });
}

fn welcome(ui: &mut Ui, config: &Config) {
    ui.add_space(12.0);
    theme::card(ui, "Your first clip", |ui| {
        let step = |ui: &mut Ui, number: usize, text: &str| {
            ui.horizontal(|ui| {
                let (area, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                let painter = ui.painter();
                painter.circle_filled(area.center(), 14.0, theme::BLUE.gamma_multiply(0.2));
                let font = FontId::new(14.0, theme::bold());
                let centre = Align2::CENTER_CENTER;
                painter.text(area.center(), centre, number, font, theme::BLUE);
                ui.label(text);
            });
        };
        step(ui, 1, "Start a game.");
        step(
            ui,
            2,
            "The icon next to the clock turns red when it is recorded.",
        );
        step(ui, 3, "When something great happens, press these keys:");
        for length in &config.clip.lengths {
            ui.horizontal(|ui| {
                ui.add_space(36.0);
                theme::keys(ui, &length.hotkey, Sense::hover(), false);
                ui.label(format!("saves the last {} seconds", length.seconds));
            });
        }
        theme::line(ui);
        theme::note(
            ui,
            "Is a game not recognised? Add it on the page \"Games and screens\".",
        );
    });
}

/// Draws one clip, and returns what was clicked.
fn card(
    ui: &mut Ui,
    clip: &Clip,
    picture: Option<&TextureHandle>,
    size: Vec2,
    uploads: &Uploads,
) -> Option<Action> {
    let mut action = None;
    let name = name(clip);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let radius = CornerRadius::same(10);
    ui.painter().rect_filled(area, radius, CARD);

    let top = Rect::from_min_size(area.min, vec2(size.x, size.y - TEXT_HEIGHT));
    let play = ui.interact(top, Id::unique(("play", &clip.path)), Sense::click());
    play.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Play {name}")));
    let top_radius = CornerRadius {
        sw: 0,
        se: 0,
        ..radius
    };
    match picture {
        Some(picture) => {
            // Fill the area, and cut off what sticks out.
            let shape = picture.resolution_vec2();
            let scale = (top.width() / shape.x).max(top.height() / shape.y);
            let part = top.size() / (shape * scale);
            let uv = Rect::from_center_size([0.5, 0.5].into(), part);
            Image::new(picture)
                .uv(uv)
                .corner_radius(top_radius)
                .paint_at(ui, top);
        }
        None => {
            ui.painter().rect_filled(top, top_radius, LINE);
        }
    }
    if ui.rect_contains_pointer(area) {
        let line = Stroke::new(1.0, theme::BLUE);
        ui.painter()
            .rect_stroke(area, radius, line, StrokeKind::Inside);
    }
    if play.hovered() {
        let painter = ui.painter();
        painter.rect_filled(top, top_radius, Color32::from_black_alpha(90));
        painter.circle_filled(top.center(), 22.0, theme::BLUE);
        let c = top.center();
        let arrow = [vec2(-6.0, -9.0), vec2(10.0, 0.0), vec2(-6.0, 9.0)].map(|p| c + p);
        painter.add(Shape::convex_polygon(
            arrow.to_vec(),
            Color32::WHITE,
            Stroke::NONE,
        ));
    }
    if play.clicked() {
        action = Some(Action::Play);
    }
    if let Some(details) = &clip.details {
        let seconds = details.length_seconds.round() as u64;
        let text = format!("{}:{:02}", seconds / 60, seconds % 60);
        let text = ui
            .painter()
            .layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
        let label = Align2::RIGHT_BOTTOM.anchor_size(
            top.right_bottom() - vec2(6.0, 6.0),
            text.size() + vec2(10.0, 4.0),
        );
        ui.painter()
            .rect_filled(label, 4.0, Color32::from_black_alpha(170));
        ui.painter()
            .galley(label.min + vec2(5.0, 2.0), text, Color32::WHITE);
    }

    let below = Rect::from_min_max(top.left_bottom(), area.max).shrink2(vec2(10.0, 8.0));
    // Not part of the row, which would lose the gap between cards.
    let mut below = ui.new_child(
        UiBuilder::new()
            .max_rect(below)
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut below;
    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
    ui.spacing_mut().button_padding = vec2(6.0, 2.0);
    ui.horizontal(|ui| {
        // The buttons end exactly where the line below ends.
        let gap = ui.spacing().item_spacing.x;
        let star = if clip.details.is_some() {
            24.0 + gap
        } else {
            0.0
        };
        let text = ui.available_width() - MORE.x - gap - star;
        ui.allocate_ui(vec2(text, 24.0), |ui| {
            ui.set_width(text);
            ui.add(Label::new(theme::title(&name, 14.5)).truncate())
                .on_hover_text(&name);
        });
        if clip.details.is_some() {
            let favorite = is_favorite(clip);
            let colour = if favorite { AMBER } else { FAINT };
            let (place, star) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let hovered = star.hovered();
            draw_star(
                ui,
                place,
                if hovered { theme::TEXT } else { colour },
                favorite,
            );
            let star = star.on_hover_text(if favorite {
                "Favorite: never deleted to make room"
            } else {
                "Make this a favorite"
            });
            let label = format!("Favorite {name}");
            star.widget_info(|| {
                WidgetInfo::selected(Role::CheckBox, true, favorite, label.clone())
            });
            if star.clicked() {
                action = Some(Action::Favorite(!favorite));
            }
        }
        let more = more_button(ui, &format!("More for {name}"));
        Popup::menu(&more).show(|ui| {
            ui.set_min_width(130.0);
            ui.spacing_mut().button_padding = vec2(10.0, 5.0);
            if clip.details.is_some() {
                for (text, choice) in [("Cut", Action::Cut), ("Share", Action::Export)] {
                    if ui.button(text).clicked() {
                        action = Some(choice);
                        ui.close();
                    }
                }
            }
            if clip.upload_to().is_some() && ui.button("Keep on this PC").clicked() {
                action = Some(Action::KeepHere);
                ui.close();
            }
            for (text, choice) in [
                ("Rename", Action::AskForName),
                ("Show in folder", Action::ShowInFolder),
                ("Delete", Action::Delete),
            ] {
                let colour = if text == "Delete" {
                    theme::RED
                } else {
                    theme::TEXT
                };
                if ui.button(RichText::new(text).color(colour)).clicked() {
                    action = Some(choice);
                    ui.close();
                }
            }
        });
    });
    let part = uploads.clip.as_ref().filter(|(path, _)| *path == clip.path);
    let when = match (&clip.details, clip.upload_to(), part) {
        (None, ..) => "not made by Lookback".to_owned(),
        (_, Some(_), Some((_, part))) => format!("uploading, {:.0}%", part * 100.0),
        (_, Some(to), None) => {
            let name = Cloud::from_id(to).map_or("upload", Cloud::name);
            format!("waits for {name}")
        }
        (Some(details), ..) => ago(details.saved_at),
    };
    let small = |text: &str| RichText::new(text).small().color(FAINT);
    ui.spacing_mut().interact_size.y = 14.0;
    // If there is too little room, only the name of the game gets shorter.
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(small(&format!("{when}  ·  {}", size_text(clip.bytes))));
            ui.add_space(6.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(small(&game(clip))).truncate());
            });
        });
    });
    action
}

/// The size of the button with three dots.
const MORE: Vec2 = vec2(32.0, 24.0);

fn more_button(ui: &mut Ui, label: &str) -> Response {
    let (area, button) = ui.allocate_exact_size(MORE, Sense::click());
    button.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let look = ui.style().interact(&button);
    let painter = ui.painter();
    painter.rect_filled(area, 6.0, look.weak_bg_fill);
    for x in [-7.0, 0.0, 7.0] {
        painter.circle_filled(area.center() + vec2(x, 0.0), 2.2, theme::TEXT);
    }
    button.on_hover_text("Cut, share, rename or delete")
}

fn draw_star(ui: &Ui, area: Rect, colour: Color32, full: bool) {
    let corner = |i: usize| {
        let radius = if i.is_multiple_of(2) { 9.0 } else { 4.0 };
        let angle = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
        area.center() + radius * vec2(angle.cos(), angle.sin())
    };
    let corners: Vec<_> = (0..10).map(corner).collect();
    if full {
        // Only shapes without dents can be filled, so fill it in slices.
        for i in 0..10 {
            let slice = vec![area.center(), corners[i], corners[(i + 1) % 10]];
            ui.painter().add(Shape::convex_polygon(
                slice,
                colour,
                Stroke::new(0.5, colour),
            ));
        }
    } else {
        ui.painter()
            .add(Shape::closed_line(corners, Stroke::new(1.3, colour)));
    }
}

fn is_favorite(clip: &Clip) -> bool {
    clip.details.as_ref().is_some_and(|d| d.favorite)
}

pub fn name(clip: &Clip) -> String {
    let name = clip.path.file_stem().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// The game, or the folder for videos that Lookback did not make.
fn game(clip: &Clip) -> String {
    if let Some(details) = &clip.details {
        return details.title.clone();
    }
    let folder = clip.path.parent().and_then(Path::file_name);
    folder.unwrap_or_default().to_string_lossy().into_owned()
}

/// How long ago a moment was, in words. `time` is in milliseconds since 1970.
fn ago(time: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |now| now.as_millis() as u64);
    let minutes = now.saturating_sub(time) / 60_000;
    let text = |count: u64, unit: &str| {
        let end = if count == 1 { "" } else { "s" };
        format!("{count} {unit}{end} ago")
    };
    match minutes {
        0 => "just now".to_owned(),
        1..60 => text(minutes, "minute"),
        60..1440 => text(minutes / 60, "hour"),
        1440..43_200 => text(minutes / 1440, "day"),
        43_200..525_600 => text(minutes / 43_200, "month"),
        _ => text(minutes / 525_600, "year"),
    }
}

/// Small pictures of clips, made in the background when they are first needed.
struct Pictures {
    /// `None` while a picture is being made, or if that failed.
    ready: HashMap<PathBuf, Option<TextureHandle>>,
    ask: Sender<PathBuf>,
    made: Receiver<(PathBuf, Picture)>,
}

impl Pictures {
    fn new(make: fn(&Path) -> Option<Picture>) -> Self {
        let (ask, asked) = channel::<PathBuf>();
        let (done, made) = channel();
        // The thread ends when the window, and with it `ask`, is gone.
        thread::spawn(move || {
            for path in asked {
                if let Some(picture) = make(&path)
                    && done.send((path, picture)).is_err()
                {
                    return;
                }
            }
        });
        Self {
            ready: HashMap::new(),
            ask,
            made,
        }
    }

    fn receive(&mut self, context: &Context) {
        for (path, picture) in self.made.try_iter() {
            let size = [picture.width, picture.height];
            let image = ColorImage::from_rgba_unmultiplied(size, &picture.rgba);
            let texture =
                context.load_texture(path.to_string_lossy(), image, TextureOptions::LINEAR);
            self.ready.insert(path, Some(texture));
        }
        if self.ready.values().any(Option::is_none) {
            context.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn get(&mut self, clip: &Clip) -> Option<&TextureHandle> {
        if !self.ready.contains_key(&clip.path) {
            self.ready.insert(clip.path.clone(), None);
            let _ = self.ask.send(clip.path.clone());
        }
        self.ready[&clip.path].as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_easy_to_read() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = now.as_millis() as u64;
        let minute = 60_000;
        for (minutes, expected) in [
            (0, "just now"),
            (1, "1 minute ago"),
            (59, "59 minutes ago"),
            (60, "1 hour ago"),
            (60 * 24 * 3, "3 days ago"),
            (60 * 24 * 400, "1 year ago"),
        ] {
            assert_eq!(ago(now - minutes * minute), expected);
        }
    }
}
