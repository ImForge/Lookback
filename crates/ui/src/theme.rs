//! Colours, sizes and the few shapes that every page uses.

use std::sync::Arc;

use eframe::egui::{
    Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions,
    FontFamily, FontId, Frame, Galley, Id, Layout, Margin, Modal, Rect, Response, RichText, Role,
    Sense, Stroke, StrokeKind, TextStyle, Theme, Ui, Vec2, Visuals, WidgetInfo, pos2, vec2,
};
use lookback_config::Config;
use lookback_storage::size_text;

pub const BACKGROUND: Color32 = Color32::from_rgb(13, 15, 20);
pub const SIDE: Color32 = Color32::from_rgb(18, 21, 28);
pub const CARD: Color32 = Color32::from_rgb(24, 28, 37);
pub const LINE: Color32 = Color32::from_rgb(42, 48, 62);
pub const TEXT: Color32 = Color32::from_rgb(230, 233, 240);
pub const FAINT: Color32 = Color32::from_rgb(158, 166, 183);
pub const BLUE: Color32 = Color32::from_rgb(76, 128, 255);
pub const RED: Color32 = Color32::from_rgb(235, 95, 85);
pub const AMBER: Color32 = Color32::from_rgb(225, 160, 50);
pub const GREEN: Color32 = Color32::from_rgb(65, 175, 110);

/// The thicker letters for titles.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Text in thicker letters.
pub fn title(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold()))
}

pub fn set(context: &Context) {
    // The font that the rest of Windows uses. Other systems keep egui's own.
    let mut fonts = FontDefinitions::default();
    let own = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(bold(), own);
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (bold(), "seguisb.ttf"),
    ] {
        if let Ok(font) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) {
            fonts
                .font_data
                .insert(file.to_owned(), Arc::new(FontData::from_owned(font)));
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, file.to_owned());
        }
    }
    context.set_fonts(fonts);

    context.set_theme(Theme::Dark);
    context.all_styles_mut(|style| {
        for (kind, size) in [
            (TextStyle::Small, 12.5),
            (TextStyle::Body, 14.5),
            (TextStyle::Button, 14.5),
            (TextStyle::Heading, 26.0),
        ] {
            let family = match kind {
                TextStyle::Heading => bold(),
                _ => FontFamily::Proportional,
            };
            style.text_styles.insert(kind, FontId::new(size, family));
        }
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.slider_width = 220.0;
        style.spacing.icon_width = 18.0;

        style.visuals = Visuals::dark();
        let visuals = &mut style.visuals;
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = CARD;
        visuals.window_stroke = Stroke::new(1.0, LINE);
        visuals.window_corner_radius = CornerRadius::same(12);
        visuals.menu_corner_radius = CornerRadius::same(8);
        visuals.extreme_bg_color = Color32::from_rgb(10, 12, 16);
        visuals.text_edit_bg_color = Some(Color32::from_rgb(33, 38, 50));
        visuals.selection.bg_fill = BLUE;
        visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.hyperlink_color = BLUE;
        visuals.slider_trailing_fill = true;
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = TEXT;
        widgets.noninteractive.bg_stroke.color = LINE;
        for (widget, fill) in [
            (&mut widgets.inactive, Color32::from_rgb(47, 53, 67)),
            (&mut widgets.hovered, Color32::from_rgb(60, 67, 85)),
            (&mut widgets.active, Color32::from_rgb(70, 79, 100)),
            (&mut widgets.open, Color32::from_rgb(55, 62, 78)),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.fg_stroke.color = TEXT;
            widget.corner_radius = CornerRadius::same(7);
        }
    });
}

/// The room between the edge of a card and what is in it.
const EDGE: f32 = 18.0;

/// A titled box with rounded corners around things that belong together.
pub fn card<T>(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui) -> T) -> T {
    ui.label(title(name, 14.0).color(FAINT));
    let inner = Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, Color32::from_rgb(33, 38, 50)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(EDGE as i8, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        })
        .inner;
    ui.add_space(12.0);
    inner
}

/// A box in front of everything else, for one thing that needs attention.
pub fn modal(name: &str) -> Modal {
    let frame = Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(20));
    Modal::new(Id::unique(name)).frame(frame)
}

/// A thin line between two settings in a card.
pub fn line(ui: &mut Ui) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    let across = (area.left() - EDGE)..=(area.right() + EDGE);
    let stroke = Stroke::new(1.0, Color32::from_rgb(33, 38, 50));
    ui.painter().hline(across, area.center().y, stroke);
}

/// A setting: its name and what it does on the left, the control on the right.
pub fn row<T>(ui: &mut Ui, name: &str, about: &str, control: impl FnOnce(&mut Ui, Id) -> T) -> T {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        // The control may be as wide as it likes, the text gets the rest.
        let id = ui.scope_id().with(("row", name));
        let wide = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(220.0);
        let text = (ui.available_width() - wide - 24.0).max(120.0);
        let label = if about.is_empty() {
            ui.label(name).id
        } else {
            let texts = ui.vertical(|ui| {
                ui.set_width(text);
                ui.spacing_mut().item_spacing.y = 2.0;
                let label = ui.label(name).id;
                note(ui, about);
                label
            });
            texts.inner
        };
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let control = ui.horizontal(|ui| control(ui, label));
            ui.data_mut(|data| data.insert_temp(id, control.response.rect.width()));
            control.inner
        })
        .inner
    })
    .inner
}

/// A setting that is on or off. A click anywhere on it changes it.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str, about: &str) -> Response {
    let mut response = option(ui, name, about, Role::CheckBox, *on, |ui, area, hovered| {
        let part = ui.animate_bool(ui.scope_id().with(name), *on);
        let track = Rect::from_center_size(area.center(), vec2(38.0, 22.0));
        let off = if hovered { FAINT } else { LINE };
        let colour = off.lerp_to_gamma(BLUE, part);
        let painter = ui.painter();
        painter.rect_filled(track, 11.0, colour);
        let x = track.left() + 11.0 + 16.0 * part;
        painter.circle_filled(pos2(x, track.center().y), 8.0, Color32::WHITE);
    });
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
}

/// One of several choices. A click anywhere on it chooses it.
pub fn choice(ui: &mut Ui, chosen: bool, name: &str, about: &str) -> bool {
    option(
        ui,
        name,
        about,
        Role::RadioButton,
        chosen,
        |ui, area, hovered| {
            let centre = pos2(area.right() - 11.0, area.center().y);
            let painter = ui.painter();
            if chosen {
                painter.circle_filled(centre, 10.0, BLUE);
                painter.circle_filled(centre, 4.0, Color32::WHITE);
            } else {
                let colour = if hovered { FAINT } else { LINE };
                painter.circle_stroke(centre, 9.0, Stroke::new(2.0, colour));
            }
        },
    )
    .clicked()
}

/// A large button for one of a few choices next to each other.
pub fn tile(ui: &mut Ui, chosen: bool, name: &str, about: &str) -> bool {
    let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), chosen, name));
    let (fill, stroke) = match (chosen, response.hovered()) {
        (true, _) => (BLUE.gamma_multiply(0.18), Stroke::new(1.5, BLUE)),
        (_, true) => (Color32::from_rgb(36, 42, 55), Stroke::new(1.0, FAINT)),
        _ => (Color32::from_rgb(30, 35, 46), Stroke::new(1.0, LINE)),
    };
    let painter = ui.painter_at(area);
    painter.rect(area, 10.0, fill, stroke, StrokeKind::Inside);
    let left = area.left_center() + vec2(14.0, 0.0);
    let name_font = FontId::new(15.0, bold());
    painter.text(
        left - vec2(0.0, 1.0),
        Align2::LEFT_BOTTOM,
        name,
        name_font,
        TEXT,
    );
    let about_font = FontId::proportional(12.5);
    painter.text(
        left + vec2(0.0, 3.0),
        Align2::LEFT_TOP,
        about,
        about_font,
        FAINT,
    );
    response.clicked()
}

/// A name with an explanation, and a sign on the right that `draw` makes.
fn option(
    ui: &mut Ui,
    name: &str,
    about: &str,
    role: Role,
    on: bool,
    draw: impl FnOnce(&Ui, Rect, bool),
) -> Response {
    const SIGN: Vec2 = vec2(38.0, 24.0);
    let width = ui.available_width() - SIGN.x - 24.0;
    let small = FontId::proportional(12.5);
    let body = TextStyle::Body.resolve(ui.style());
    let painter = ui.painter();
    let name_text = painter.layout(name.to_owned(), body, TEXT, width);
    let about_text = painter.layout(about.to_owned(), small, FAINT, width);
    let gap = if about.is_empty() { 0.0 } else { 3.0 };
    let below = if about.is_empty() {
        0.0
    } else {
        about_text.size().y
    };
    let height = (name_text.size().y + gap + below).max(SIGN.y);
    let size = vec2(ui.available_width(), height);
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(role, ui.is_enabled(), on, name));
    if response.has_focus() {
        let stroke = Stroke::new(1.0, BLUE);
        let around = area.expand2(vec2(8.0, 5.0));
        ui.painter()
            .rect_stroke(around, 8.0, stroke, StrokeKind::Middle);
    }
    let top = area.center().y - (name_text.size().y + gap + below) / 2.0;
    let second = top + name_text.size().y + gap;
    ui.painter().galley(pos2(area.left(), top), name_text, TEXT);
    ui.painter()
        .galley(pos2(area.left(), second), about_text, FAINT);
    let sign = Rect::from_min_max(pos2(area.right() - SIGN.x, area.top()), area.max);
    draw(ui, sign, response.hovered());
    if response.hovered() {
        ui.set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

/// Draws keys as they look on a keyboard, such as `Ctrl+Shift+F10`.
pub fn keys(ui: &mut Ui, keys: &str, sense: Sense, chosen: bool) -> Response {
    let font = FontId::new(13.0, bold());
    let caps: Vec<_> = keys
        .split('+')
        .map(|key| {
            ui.painter()
                .layout_no_wrap(key.to_owned(), font.clone(), TEXT)
        })
        .collect();
    let wide = |text: &Arc<Galley>| (text.size().x + 16.0).max(26.0);
    let width = caps.iter().map(wide).sum::<f32>() + 4.0 * (caps.len() - 1) as f32;
    let (area, response) = ui.allocate_exact_size(vec2(width, 28.0), sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), keys));
    let fill = match (chosen, response.hovered() && sense.senses_click()) {
        (true, _) => BLUE,
        (_, true) => Color32::from_rgb(66, 74, 95),
        _ => Color32::from_rgb(47, 53, 68),
    };
    let mut x = area.left();
    for text in caps {
        let cap = Rect::from_min_size(pos2(x, area.top()), vec2(wide(&text), 25.0));
        x = cap.right() + 4.0;
        let painter = ui.painter();
        // The side of the key, below its top.
        painter.rect_filled(cap.translate(vec2(0.0, 3.0)), 6.0, fill.gamma_multiply(0.5));
        painter.rect_filled(cap, 6.0, fill);
        painter.galley(cap.center() - text.size() / 2.0, text, TEXT);
    }
    response
}

pub fn note(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).small().color(FAINT))
}

/// The main button of a page.
pub fn main_button(text: &str) -> eframe::egui::Button<'_> {
    eframe::egui::Button::new(title(text, 14.5).color(Color32::WHITE)).fill(BLUE)
}

/// A thin bar that shows how full the space for clips is.
pub fn space_bar(ui: &mut Ui, config: &Config, used_bytes: u64) {
    let storage = &config.storage;
    let max = storage.max_storage_gb * 1e9;
    let part = if max > 0.0 {
        used_bytes as f64 / max
    } else {
        1.0
    };
    let colour = if part >= 1.0 {
        RED
    } else if part * 100.0 >= f64::from(storage.warn_at_percent) {
        AMBER
    } else {
        GREEN
    };
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(area, 3.0, LINE);
    // Never shorter than it is high, so that it stays round.
    let width = (area.width() * part.min(1.0) as f32).max(area.height());
    let full = Rect::from_min_max(area.min, pos2(area.left() + width, area.bottom()));
    ui.painter().rect_filled(full, 3.0, colour);
}

/// How loud something is, from 0 to 1.
pub fn level_bar(ui: &mut Ui, level: f32) {
    let width = ui.available_width().min(300.0);
    let (area, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
    ui.painter().rect_filled(area, 5.0, LINE);
    // People hear in steps of ten times as loud, so -60 dB is the left end.
    let part = (1.0 + 20.0 * level.max(1e-6).log10() / 60.0).clamp(0.0, 1.0);
    let colour = if level >= 0.99 { RED } else { GREEN };
    let width = (area.width() * part).max(area.height());
    let full = Rect::from_min_max(area.min, pos2(area.left() + width, area.bottom()));
    ui.painter().rect_filled(full, 5.0, colour);
}

/// Such as `1.2 GB of 5.0 GB used`.
pub fn space_text(config: &Config, used_bytes: u64) -> String {
    let max = (config.storage.max_storage_gb * 1e9) as u64;
    format!("{} of {} used", size_text(used_bytes), size_text(max))
}
