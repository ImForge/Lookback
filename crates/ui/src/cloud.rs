//! The choice where new clips go, and signing in to that place.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
    time::Duration,
};

use eframe::egui::{RichText, Ui};
use lookback_config::{Cloud, Place, Storage};

use crate::{
    CloudState, System,
    theme::{self, AMBER, GREEN, RED, line, note, row},
};

/// What the window knows about the person's accounts.
#[derive(Default)]
pub struct Accounts {
    signing_in: Option<SigningIn>,
    /// Why the last sign-in did not work.
    problem: Option<(Cloud, String)>,
}

struct SigningIn {
    cloud: Cloud,
    done: Receiver<Result<(), String>>,
    /// Set it to false to stop.
    go_on: Arc<AtomicBool>,
}

impl Drop for SigningIn {
    fn drop(&mut self) {
        self.go_on.store(false, Ordering::Relaxed);
    }
}

impl Accounts {
    /// The card that asks where new clips go.
    pub fn show(&mut self, ui: &mut Ui, storage: &mut Storage, system: &dyn System) {
        self.listen();
        ui.columns(3, |columns| {
            let chosen = storage.save_to == Place::Pc;
            if theme::tile(&mut columns[0], chosen, "This PC", "In your clips folder") {
                storage.save_to = Place::Pc;
            }
            for (ui, cloud) in columns[1..].iter_mut().zip(Cloud::ALL) {
                let state = system.cloud(cloud);
                let about = match state {
                    CloudState::SignedIn => "Signed in",
                    CloudState::SignedOut => "Not signed in",
                    CloudState::Missing => "Not in this copy",
                };
                let chosen = storage.save_to == cloud.place();
                ui.add_enabled_ui(chosen || state != CloudState::Missing, |ui| {
                    if theme::tile(ui, chosen, cloud.name(), about) {
                        storage.save_to = cloud.place();
                    }
                });
            }
        });
        ui.add_space(4.0);
        let Some(cloud) = storage.save_to.cloud() else {
            note(ui, "Nothing leaves this PC.");
            return;
        };
        self.account(ui, cloud, system);
        line(ui);
        theme::switch(
            ui,
            &mut storage.upload_after_game,
            "Upload only when no game is open",
            "Uploads use your internet connection. Turn this on if your game gets slow or laggy \
             after you save a clip.",
        );
        line(ui);
        note(
            ui,
            "A new clip is on this PC only until its upload is complete, and is then deleted \
             here for good. If the upload does not work, it stays and Lookback tries again. \
             Clips you already have stay where they are.",
        );
    }

    fn account(&mut self, ui: &mut Ui, cloud: Cloud, system: &dyn System) {
        let name = cloud.name();
        if self.signing_in.as_ref().is_some_and(|s| s.cloud == cloud) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Sign in on the page that opened in your browser.");
                if ui.button("Cancel").clicked() {
                    self.signing_in = None;
                }
            });
            ui.request_repaint_after(Duration::from_millis(100));
            return;
        }
        match system.cloud(cloud) {
            CloudState::SignedIn => {
                let folder = match cloud {
                    Cloud::GoogleDrive => "Clips go to the folder Lookback.",
                    Cloud::OneDrive => "Clips go to the folder Apps, Lookback.",
                };
                let about = format!("{folder} Lookback cannot see your other files.");
                row(ui, &format!("Signed in to {name}"), &about, |ui, _| {
                    if ui.button("Sign out").clicked() {
                        self.problem = system.sign_out(cloud).err().map(|e| (cloud, e));
                    }
                });
            }
            CloudState::SignedOut => {
                let text = format!("New clips wait on this PC until you sign in to {name}.");
                ui.label(RichText::new(text).color(AMBER));
                let button = theme::main_button(match cloud {
                    Cloud::GoogleDrive => "Sign in with Google",
                    Cloud::OneDrive => "Sign in with Microsoft",
                });
                if ui.add(button).clicked() {
                    let go_on = Arc::new(AtomicBool::new(true));
                    self.problem = None;
                    // This stops an older one.
                    self.signing_in = Some(SigningIn {
                        cloud,
                        done: system.sign_in(cloud, go_on.clone()),
                        go_on,
                    });
                }
                if cloud == Cloud::OneDrive {
                    note(
                        ui,
                        "This needs a personal account, not one from work or school.",
                    );
                }
            }
            CloudState::Missing => {
                let text = format!(
                    "This copy of Lookback was built without {name}. New clips wait on this PC. \
                     Choose \"This PC\" to keep them here."
                );
                ui.label(RichText::new(text).color(AMBER));
            }
        }
        if let Some((about, problem)) = &self.problem
            && *about == cloud
        {
            ui.colored_label(RED, problem);
        }
    }

    fn listen(&mut self) {
        let Some(signing_in) = &self.signing_in else {
            return;
        };
        let result = match signing_in.done.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Signing in stopped.".to_owned()),
        };
        self.problem = result.err().map(|problem| (signing_in.cloud, problem));
        self.signing_in = None;
    }
}

/// Says on the Clips page where new clips are, because they are not there.
pub fn banner(ui: &mut Ui, cloud: Cloud, system: &dyn System) -> Result<(), String> {
    let mut result = Ok(());
    let status = system.uploads();
    let signed_in = system.cloud(cloud) == CloudState::SignedIn;
    ui.horizontal(|ui| {
        let (colour, text) = if !signed_in {
            let text = "New clips wait here. Sign in on the Storage page to send them to";
            (AMBER, format!("{text} {}.", cloud.name()))
        } else if status.text.is_empty() {
            (GREEN, format!("New clips go to {}.", cloud.name()))
        } else {
            (AMBER, status.text)
        };
        if signed_in && ui.button(format!("Open {}", cloud.name())).clicked() {
            result = system.open_cloud(cloud);
        }
        ui.add(eframe::egui::Label::new(RichText::new(text).color(colour)).wrap());
    });
    result
}
