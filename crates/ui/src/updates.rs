//! News about newer versions of Lookback.

use std::{
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
    time::Duration,
};

use eframe::egui::{RichText, Ui};

use crate::{
    System,
    theme::{self, GREEN, RED, note},
};

type Answer = Result<Option<String>, String>;

#[derive(Default)]
pub enum Updates {
    #[default]
    NotAsked,
    Asking(Receiver<Answer>),
    Known(Answer),
}

impl Updates {
    pub fn ask(&mut self, system: &dyn System) {
        let (send, answer) = channel();
        let find = system.update_finder();
        // Nobody listens anymore once the window is closed.
        thread::spawn(move || send.send(find()));
        *self = Self::Asking(answer);
    }

    fn listen(&mut self) {
        if let Self::Asking(answer) = self {
            match answer.try_recv() {
                Ok(answer) => *self = Self::Known(answer),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    *self = Self::Known(Err("The search stopped.".to_owned()));
                }
            }
        }
    }

    /// The newer version, if one is known.
    pub fn newer(&mut self) -> Option<&str> {
        self.listen();
        match self {
            Self::Known(Ok(Some(version))) => Some(version),
            _ => None,
        }
    }

    /// The part of the General page.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        automatic: &mut bool,
        system: &dyn System,
    ) -> Result<(), String> {
        let mut result = Ok(());
        self.listen();
        ui.label(concat!("You have Lookback ", env!("CARGO_PKG_VERSION")));
        match self {
            Self::NotAsked => {}
            Self::Asking(_) => {
                ui.spinner();
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            Self::Known(Ok(None)) => {
                ui.colored_label(GREEN, "This is the newest version.");
            }
            Self::Known(Ok(Some(version))) => {
                ui.label(RichText::new(format!("Lookback {version} is out.")).strong());
                if ui
                    .add(theme::main_button("Open the download page"))
                    .clicked()
                {
                    result = system.open_download_page();
                }
                note(
                    ui,
                    "Quit Lookback in the menu of its icon, and put the new file in the place of \
                     the old one. Your clips and settings stay.",
                );
            }
            Self::Known(Err(problem)) => {
                ui.colored_label(RED, problem.as_str());
            }
        }
        if !matches!(self, Self::Asking(_)) && ui.button("Look for a newer version").clicked() {
            self.ask(system);
        }
        theme::line(ui);
        theme::switch(
            ui,
            automatic,
            "Look whenever this window opens",
            "This asks GitHub, where Lookback is made. Lookback uses the internet for nothing \
             else.",
        );
        result
    }
}
