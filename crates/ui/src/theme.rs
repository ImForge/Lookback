//! Colours, sizes and the few shapes that every page uses.

use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    Rect, Response, RichText, Sense, Stroke, TextStyle, Theme, Ui, Vec2, Visuals, pos2, vec2,
};
use lookback_config::Config;
use lookback_storage::size_text;

pub const BACKGROUND: Color32 = Color32::from_rgb(18, 20, 26);
pub const SIDE: Color32 = Color32::from_rgb(24, 27, 35);
pub const CARD: Color32 = Color32::from_rgb(31, 35, 45);
pub const LINE: Color32 = Color32::from_rgb(48, 54, 68);
pub const TEXT: Color32 = Color32::from_rgb(230, 233, 240);
pub const FAINT: Color32 = Color32::from_rgb(158, 166, 183);
pub const BLUE: Color32 = Color32::from_rgb(70, 120, 235);
pub const RED: Color32 = Color32::from_rgb(235, 95, 85);
pub const AMBER: Color32 = Color32::from_rgb(225, 160, 50);
pub const GREEN: Color32 = Color32::from_rgb(65, 175, 110);

pub fn set(context: &Context) {
    // The font that the rest of Windows uses. Other systems keep egui's own.
    if let Ok(font) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        let mut fonts = FontDefinitions::default();
        let name = "Segoe UI".to_owned();
        fonts
            .font_data
            .insert(name.clone(), Arc::new(FontData::from_owned(font)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, name);
        context.set_fonts(fonts);
    }

    context.set_theme(Theme::Dark);
    context.all_styles_mut(|style| {
        for (kind, size) in [
            (TextStyle::Small, 12.5),
            (TextStyle::Body, 14.5),
            (TextStyle::Button, 14.5),
            (TextStyle::Heading, 22.0),
        ] {
            style
                .text_styles
                .insert(kind, FontId::new(size, FontFamily::Proportional));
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
        visuals.extreme_bg_color = Color32::from_rgb(14, 16, 21);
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

/// A box with rounded corners around things that belong together.
pub fn card<T>(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui) -> T) -> T {
    let inner = Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(16.0));
            ui.add_space(4.0);
            content(ui)
        })
        .inner;
    ui.add_space(6.0);
    inner
}

pub fn note(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).small().color(FAINT))
}

/// The main button of a page.
pub fn main_button(text: &str) -> eframe::egui::Button<'_> {
    eframe::egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(BLUE)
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
