//! The box to make a smaller copy of a clip, for apps that refuse large files.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use eframe::egui::{Button, Context, DragValue, ProgressBar};
use lookback_config::Config;
use lookback_storage::{Clip, Library, size_text};

use crate::{
    Shrink, System,
    clips::name,
    theme::{self, note},
};

const MB: u64 = 1_000_000;
/// The first is what Discord allows without paying.
const SIZES: [u64; 4] = [10, 25, 50, 100];

enum News {
    Part(f32),
    /// Where the copy is.
    Done(Result<PathBuf, String>),
}

pub struct Export {
    clip: Clip,
    megabytes: u64,
    working: Option<Working>,
}

struct Working {
    part: f32,
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
}

impl Drop for Working {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Export {
    pub fn new(clip: &Clip) -> Self {
        Self {
            clip: clip.clone(),
            megabytes: SIZES[0],
            working: None,
        }
    }

    /// Returns something once the box should close.
    pub fn show(
        &mut self,
        context: &Context,
        system: &dyn System,
        config: &Config,
    ) -> Option<Result<(), String>> {
        if let Some(working) = &mut self.working {
            loop {
                match working.news.try_recv() {
                    Ok(News::Part(part)) => working.part = part,
                    Ok(News::Done(Ok(path))) => return Some(system.show_in_folder(&path)),
                    Ok(News::Done(Err(error))) => return Some(Err(error)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        return Some(Err("The copy could not be made.".to_owned()));
                    }
                }
            }
            context.request_repaint_after(Duration::from_millis(100));
        }

        let mut result = None;
        let modal = theme::modal("export").show(context, |ui| {
            ui.set_width(420.0);
            let title = format!("Smaller copy of {}", name(&self.clip));
            ui.label(theme::title(title, 18.0));
            if let Some(working) = &self.working {
                ui.add(ProgressBar::new(working.part).show_percentage());
                if ui.button("Stop").clicked() {
                    result = Some(Ok(()));
                }
                return;
            }
            note(
                ui,
                "Chat apps refuse large files. Discord, for example, takes 10 MB without paying. \
                 The clip you have now stays as it is.",
            );
            ui.horizontal(|ui| {
                for size in SIZES {
                    let button = Button::new(format!("{size} MB")).selected(self.megabytes == size);
                    if ui.add(button).clicked() {
                        self.megabytes = size;
                    }
                }
                ui.label("or");
                let other = DragValue::new(&mut self.megabytes)
                    .range(1..=2000)
                    .suffix(" MB at most");
                ui.add(other);
            });
            let fits = self.clip.bytes <= self.megabytes * MB;
            if fits {
                ui.label(format!(
                    "This clip has only {}, so you can share it as it is.",
                    size_text(self.clip.bytes)
                ));
            } else {
                note(
                    ui,
                    "Less space means less quality, and a smaller picture for long clips. Cut the \
                     clip first to get the most out of it.",
                );
            }
            ui.horizontal(|ui| {
                let button = theme::main_button("Make the copy");
                if ui.add_enabled(!fits, button).clicked() {
                    match system.library(config) {
                        Ok(library) => self.start(library, system.shrinker()),
                        Err(error) => result = Some(Err(error)),
                    }
                }
                if fits && ui.button("Show in folder").clicked() {
                    result = Some(system.show_in_folder(&self.clip.path));
                }
                if ui.button("Cancel").clicked() {
                    result = Some(Ok(()));
                }
            });
        });
        // A click next to the box should not throw work away.
        if modal.should_close() && self.working.is_none() {
            return Some(Ok(()));
        }
        result
    }

    /// Makes the copy in the background.
    fn start(&mut self, library: Library, shrink: Shrink) {
        let (tell, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.working = Some(Working {
            part: 0.0,
            news,
            stop: stop.clone(),
        });
        let clip = self.clip.clone();
        let megabytes = self.megabytes;
        thread::spawn(move || {
            let mut progress = |part| {
                // An error means that the window is gone.
                tell.send(News::Part(part)).is_ok() && !stop.load(Ordering::Relaxed)
            };
            let made = make(&library, &clip, megabytes, shrink, &mut progress);
            let _ = tell.send(News::Done(made));
        });
    }
}

fn make(
    library: &Library,
    clip: &Clip,
    megabytes: u64,
    shrink: Shrink,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<PathBuf, String> {
    let mut details = clip.details.clone().ok_or("Lookback did not make this")?;
    details.favorite = false;
    // The person wants to send this file, so it stays here.
    details.upload_to = None;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    details.saved_at = now.map_or(details.saved_at, |now| now.as_millis() as u64);
    let max_bytes = megabytes * MB;
    let write = |path: &Path| shrink(&clip.path, path, max_bytes, progress);
    library
        .save(
            &format!("{} ({megabytes} MB)", name(clip)),
            details,
            max_bytes,
            write,
        )
        .map(|(copy, _)| copy.path)
        .map_err(|error| error.to_string())
}
