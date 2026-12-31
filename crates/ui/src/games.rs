//! The page where the person chooses what is recorded.

use std::time::{Duration, Instant};

use eframe::egui::{Label, RichText, Role, TextEdit, Ui, WidgetInfo};
use lookback_config::Config;

use crate::{
    Program, System,
    theme::{self, card, line, note},
};

/// Looking for programs takes a moment, so this is not done for every picture.
const LOOK_EVERY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Games {
    screens: Vec<String>,
    programs: Vec<Program>,
    looked: Option<Instant>,
    /// The program that is being added, and the name typed so far.
    adding: Option<(Program, String)>,
}

impl Games {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        config: &mut Config,
        system: &dyn System,
    ) -> Result<(), String> {
        if self.looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
            self.looked = Some(Instant::now());
            self.screens = system.screens();
            self.programs = system.open_programs();
        }
        card(ui, "What to record", |ui| {
            let screen = &mut config.capture.screen;
            let games = (
                0,
                "Games, from when they open until they close".to_owned(),
                "A game is recorded by itself, even when other windows cover it.",
            );
            let screens = (1..).zip(&self.screens).map(|(number, name)| {
                let about = "Everything on it, such as messages and other programs.";
                (number, format!("All of {name}, all the time"), about)
            });
            let gone = (*screen as usize > self.screens.len()).then(|| {
                let name = format!("Screen {screen}, which is not connected now");
                (*screen, name, "")
            });
            for (number, name, about) in std::iter::once(games).chain(screens).chain(gone) {
                if number > 0 {
                    line(ui);
                }
                if theme::choice(ui, *screen == number, &name, about) {
                    *screen = number;
                }
            }
        });

        let mut result = Ok(());
        card(ui, "Is your game missing?", |ui| {
            note(
                ui,
                "Lookback knows many games. If it does not notice yours, start the game, come \
                 back here and add it. You only do this once.",
            );
            if let Some((program, name)) = &mut self.adding {
                let (mut add, mut cancel) = (false, false);
                ui.horizontal(|ui| {
                    let label = ui.label("Name of the game");
                    ui.add(TextEdit::singleline(name).desired_width(200.0))
                        .labelled_by(label.id);
                    let valid = !name.trim().is_empty();
                    add = ui
                        .add_enabled(valid, theme::main_button("Add game"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
                note(
                    ui,
                    &format!("Clips of {} go in a folder with this name.", program.exe),
                );
                if add {
                    result = system.add_game(name, &program.exe);
                }
                if add || cancel {
                    self.adding = None;
                    self.looked = None;
                }
            } else if self.programs.is_empty() {
                ui.label("No other programs are open now.");
            } else {
                for program in &self.programs {
                    line(ui);
                    ui.horizontal(|ui| {
                        let add = ui.button("Add");
                        let label = format!("Add {}", program.exe);
                        add.widget_info(|| WidgetInfo::labeled(Role::Button, true, label.clone()));
                        if add.clicked() {
                            self.adding = Some((program.clone(), program.title.clone()));
                        }
                        ui.label(RichText::new(&program.exe).color(theme::FAINT));
                        ui.add(Label::new(&program.title).truncate());
                    });
                }
            }
            line(ui);
            if ui.button("Open my list of games").clicked() {
                result = system.open(&system.games_file());
            }
        });
        result
    }
}
