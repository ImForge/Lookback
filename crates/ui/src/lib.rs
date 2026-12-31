//! The settings window.
//!
//! It only knows about settings and what to show. Everything that touches
//! Windows comes in through [`Settings`], so the window can also be opened and
//! tested on other systems.

mod keys;
mod settings;

use eframe::egui::{Vec2, ViewportBuilder};

pub use settings::Settings;

/// The title of the window.
pub const TITLE: &str = "Lookback settings";

/// Shows the window until the person closes it.
pub fn show(settings: Settings) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size(Vec2::new(520.0, 720.0))
            .with_min_inner_size(Vec2::new(420.0, 320.0)),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|start| {
            settings::set_style(&start.egui_ctx);
            Ok(Box::new(settings))
        }),
    )
    .map_err(|error| error.to_string())
}
