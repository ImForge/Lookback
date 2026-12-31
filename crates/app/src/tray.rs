//! The icon next to the clock, and its menu.

use anyhow::Context;
use lookback_config::Length;
use lookback_storage::size_text;
use lookback_ui::Picture;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{
        CheckMenuItem, Icon as MenuIcon, IconMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem,
        PredefinedMenuItem,
    },
};

use crate::library::Usage;

pub enum Action {
    /// Save this many seconds.
    Save(u64),
    /// Start or stop a session.
    Session,
    FavoriteLast(bool),
    OpenClips,
    OpenWindow,
    OpenLogs,
    Quit,
}

const START_SESSION: &str = "Record the whole session";

#[derive(Default)]
pub struct Mouse {
    /// It moved onto the icon, so the menu may open soon.
    pub entered: bool,
    pub clicked: bool,
}

pub struct Tray {
    icon: TrayIcon,
    status: MenuItem,
    /// One for each clip length.
    save: Vec<(MenuItem, u64)>,
    session: MenuItem,
    favorite: CheckMenuItem,
    storage: IconMenuItem,
    open_clips: MenuItem,
    window: MenuItem,
    open_logs: MenuItem,
    quit: MenuItem,
}

impl Tray {
    pub fn new(lengths: &[Length]) -> anyhow::Result<Self> {
        let item = |text: &str| MenuItem::new(text, true, None);
        let tray = Self {
            // A click opens the window, and a right click the menu.
            icon: TrayIconBuilder::new()
                .with_menu_on_left_click(false)
                .build()
                .context("could not add an icon next to the clock")?,
            status: MenuItem::new("", false, None),
            save: Vec::new(),
            session: MenuItem::new(START_SESSION, false, None),
            favorite: CheckMenuItem::new("Last clip is a favorite", false, false, None),
            storage: IconMenuItem::new("", false, None, None),
            open_clips: item("Open clips folder"),
            window: item("Open Lookback"),
            open_logs: item("Open log folder"),
            quit: item("Quit Lookback"),
        };
        let mut tray = tray;
        tray.set_lengths(lengths)?;
        tray.show_recording(None)?;
        Ok(tray)
    }

    /// Rebuilds the menu with an item for each clip length.
    pub fn set_lengths(&mut self, lengths: &[Length]) -> anyhow::Result<()> {
        self.save = lengths
            .iter()
            .map(|length| {
                // Text after a tab is shown on the right, like other shortcuts.
                let text = format!("Save last {} seconds\t{}", length.seconds, length.hotkey);
                (MenuItem::new(text, false, None), length.seconds)
            })
            .collect();

        let line = PredefinedMenuItem::separator;
        let (first, second, third) = (line(), line(), line());
        let mut items: Vec<&dyn IsMenuItem> = vec![&self.window, &self.status, &first];
        items.extend(self.save.iter().map(|(item, _)| item as &dyn IsMenuItem));
        items.extend([
            &self.session as &dyn IsMenuItem,
            &self.favorite,
            &second,
            &self.storage,
            &self.open_clips,
            &third,
            &self.open_logs,
            &self.quit,
        ]);
        self.icon
            .set_menu(Some(Box::new(Menu::with_items(&items)?)));
        Ok(())
    }

    /// Shows which game is being recorded, if any.
    pub fn show_recording(&self, game: Option<&str>) -> anyhow::Result<()> {
        let status = match game {
            Some(game) => format!("Recording {game}"),
            None => "Waiting for a game".to_owned(),
        };
        // In a menu, a single & would underline the next letter.
        self.status.set_text(status.replace('&', "&&"));
        // Windows cuts longer texts off, or refuses them.
        let tooltip: String = format!("Lookback: {status}").chars().take(100).collect();
        self.icon.set_tooltip(Some(tooltip))?;
        self.icon.set_icon(Some(tray_picture(game.is_some())?))?;
        Ok(())
    }

    /// Whether there is anything in memory to save.
    pub fn allow_saving(&self, allow: bool) {
        for (item, _) in &self.save {
            item.set_enabled(allow);
        }
    }

    /// Whether a session can be started or stopped, and which of the two.
    pub fn show_session(&self, allow: bool, running: bool) {
        self.session.set_enabled(allow || running);
        self.session.set_text(if running {
            "Stop and save the session"
        } else {
            START_SESSION
        });
    }

    pub fn show_usage(&self, usage: Option<&Usage>) -> anyhow::Result<()> {
        let Some(usage) = usage else {
            self.storage.set_text("The clips folder cannot be read");
            self.storage.set_icon(None);
            self.favorite.set_enabled(false);
            self.favorite.set_checked(false);
            return Ok(());
        };
        self.storage.set_text(format!(
            "Storage: {} of {} used",
            size_text(usage.bytes),
            size_text(usage.max_bytes)
        ));
        self.storage.set_icon(Some(usage_picture(usage)?));
        self.favorite
            .set_enabled(usage.newest_is_favorite.is_some());
        self.favorite
            .set_checked(usage.newest_is_favorite == Some(true));
        Ok(())
    }

    /// What the mouse did on the icon since the last call.
    pub fn mouse(&self) -> Mouse {
        let mut mouse = Mouse::default();
        for event in TrayIconEvent::receiver().try_iter() {
            match event {
                TrayIconEvent::Enter { .. } => mouse.entered = true,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => mouse.clicked = true,
                _ => {}
            }
        }
        mouse
    }

    /// What was clicked in the menu since the last call.
    pub fn actions(&self) -> Vec<Action> {
        MenuEvent::receiver()
            .try_iter()
            .filter_map(|event| {
                let id = event.id();
                if let Some((_, seconds)) = self.save.iter().find(|(item, _)| item.id() == id) {
                    return Some(Action::Save(*seconds));
                }
                if id == self.favorite.id() {
                    // Windows has already changed the tick.
                    return Some(Action::FavoriteLast(self.favorite.is_checked()));
                }
                [
                    (&self.open_clips, Action::OpenClips),
                    (&self.window, Action::OpenWindow),
                    (&self.session, Action::Session),
                    (&self.open_logs, Action::OpenLogs),
                    (&self.quit, Action::Quit),
                ]
                .into_iter()
                .find(|(item, _)| item.id() == id)
                .map(|(_, action)| action)
            })
            .collect()
    }
}

/// Width and height in pixels.
const PICTURE_SIZE: u32 = 32;

const BLUE: [u8; 3] = [60, 105, 215];
const GREY: [u8; 3] = [100, 110, 125];
const RED: [u8; 3] = [215, 60, 55];
const AMBER: [u8; 3] = [225, 150, 30];
const GREEN: [u8; 3] = [50, 150, 90];
const WHITE: [u8; 3] = [255, 255, 255];

/// A disc with an arrow that points back. It is red while recording.
fn tray_picture(recording: bool) -> anyhow::Result<Icon> {
    let disc = if recording { RED } else { GREY };
    let pixels = picture(disc);
    Ok(Icon::from_rgba(pixels, PICTURE_SIZE, PICTURE_SIZE)?)
}

/// The same picture for the window, in the colour of the program's
/// own icon.
pub fn window_picture() -> Picture {
    Picture {
        width: PICTURE_SIZE as usize,
        height: PICTURE_SIZE as usize,
        rgba: picture(BLUE),
    }
}

fn picture(disc: [u8; 3]) -> Vec<u8> {
    draw(PICTURE_SIZE, |x, y| {
        let (dx, dy) = (x - 0.5, y - 0.5);
        if dx * dx + dy * dy > 0.23 {
            return None;
        }
        let arrow = (0.27..0.66).contains(&x) && dy.abs() < (x - 0.27) * 0.62;
        Some(if arrow { WHITE } else { disc })
    })
}

/// A small meter that fills up from the bottom.
fn usage_picture(usage: &Usage) -> anyhow::Result<MenuIcon> {
    let part = usage.bytes as f32 / usage.max_bytes.max(1) as f32;
    let colour = if part >= 1.0 {
        RED
    } else if part * 100.0 >= f32::from(usage.warn_at_percent) {
        AMBER
    } else {
        GREEN
    };
    let pixels = draw(16, |x, y| {
        let inside = (0.25..0.75).contains(&x) && (0.05..0.95).contains(&y);
        let full = 0.95 - y <= part.min(1.0) * 0.9;
        inside.then_some(if full { colour } else { [170, 170, 170] })
    });
    Ok(MenuIcon::from_rgba(pixels, 16, 16)?)
}

/// Asks `colour` about 16 points in every pixel, which makes smooth edges.
/// Coordinates go from 0 to 1.
fn draw(size: u32, colour: impl Fn(f32, f32) -> Option<[u8; 3]>) -> Vec<u8> {
    const POINTS: u32 = 4;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    let scale = (size * POINTS) as f32;
    for (y, x) in (0..size).flat_map(|y| (0..size).map(move |x| (y, x))) {
        let mut sum = [0_u32; 3];
        let mut hits = 0;
        for (row, column) in (0..POINTS).flat_map(|r| (0..POINTS).map(move |c| (r, c))) {
            let at = |pixel: u32, point: u32| ((pixel * POINTS + point) as f32 + 0.5) / scale;
            if let Some(found) = colour(at(x, column), at(y, row)) {
                hits += 1;
                for (sum, value) in sum.iter_mut().zip(found) {
                    *sum += u32::from(value);
                }
            }
        }
        pixels.extend(sum.map(|sum| (sum / hits.max(1)) as u8));
        pixels.push((hits * 255 / (POINTS * POINTS)) as u8);
    }
    pixels
}
