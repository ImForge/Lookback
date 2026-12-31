//! The box to cut the start and end off a clip.
//!
//! The kept part goes in a new file exactly as it was recorded, so this is
//! quick and loses no quality. The price is that a clip can only begin on a
//! keyframe, of which there is one each second. The end can be anywhere.

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use eframe::egui::{
    Color32, ColorImage, Context, CornerRadius, Id, Image, Modal, Rect, RichText, Sense, Slider,
    TextureHandle, TextureOptions, Ui, Vec2, vec2,
};
use lookback_config::Config;
use lookback_mux::{Movie, Starts, write_mp4};
use lookback_storage::{Clip, Library};

use crate::{
    Picture, System,
    clips::name,
    theme::{self, AMBER, LINE},
};

const PICTURE: Vec2 = vec2(288.0, 162.0);
/// The shortest clip that can be left.
const SHORTEST: f64 = 0.5;

pub struct Cut {
    clip: Clip,
    starts: Vec<Duration>,
    length: f64,
    /// Which of `starts` was chosen.
    start: usize,
    /// In seconds from the start of the clip.
    end: f64,
    frames: Frames,
    /// Tells how saving went, once it is done.
    saving: Option<Receiver<Result<Saved, String>>>,
}

enum Saved {
    NewClip,
    /// A file that has to replace the clip, and its length in seconds.
    Replacement(PathBuf, f32),
}

impl Cut {
    pub fn new(
        clip: &Clip,
        make_frame: fn(&Path, Duration) -> Option<Picture>,
    ) -> Result<Self, String> {
        let starts = File::open(&clip.path)
            .map_err(|error| error.to_string())
            .and_then(|file| Starts::read(file).map_err(|error| error.to_string()))?;
        let length = starts.length.as_secs_f64();
        let mut times = starts.times;
        times.retain(|time| time.as_secs_f64() + SHORTEST <= length);
        if times.is_empty() {
            return Err("This clip is too short to cut.".to_owned());
        }
        Ok(Self {
            clip: clip.clone(),
            starts: times,
            length,
            start: 0,
            end: length,
            frames: Frames::new(clip.path.clone(), make_frame),
            saving: None,
        })
    }

    /// Returns something once the box should close.
    pub fn show(
        &mut self,
        context: &Context,
        system: &dyn System,
        config: &Config,
    ) -> Option<Result<(), String>> {
        if let Some(saving) = &self.saving {
            match saving.try_recv() {
                Ok(result) => {
                    return Some(result.and_then(|saved| self.finish(saved, system, config)));
                }
                Err(TryRecvError::Disconnected) => {
                    return Some(Err("The clip could not be cut.".to_owned()));
                }
                Err(TryRecvError::Empty) => {
                    context.request_repaint_after(Duration::from_millis(50));
                }
            }
        }

        let start = self.starts[self.start].as_secs_f64();
        // The last picture is one that is still in the clip.
        self.frames
            .ask([start, (self.end - 0.05).max(start)], context);
        let mut result = None;
        let modal = Modal::new(Id::unique("cut")).show(context, |ui| {
            ui.set_width(PICTURE.x * 2.0 + 12.0);
            ui.label(
                RichText::new(format!("Cut {}", name(&self.clip)))
                    .strong()
                    .size(16.0),
            );
            ui.add_enabled_ui(self.saving.is_none(), |ui| {
                self.choose(ui);
                ui.horizontal(|ui| {
                    if self.saving.is_some() {
                        ui.spinner();
                        ui.label("Saving");
                        return;
                    }
                    let new = ui.add(theme::main_button("Save as a new clip")).clicked();
                    let replace = ui.button("Replace the original").clicked();
                    if new || replace {
                        match system.library(config) {
                            Ok(library) => self.save(library, replace),
                            Err(error) => result = Some(Err(error)),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        result = Some(Ok(()));
                    }
                });
            });
        });
        // A clip that is being saved is finished first.
        if modal.should_close() && self.saving.is_none() {
            return Some(Ok(()));
        }
        result
    }

    fn choose(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for picture in &self.frames.pictures {
                let (area, _) = ui.allocate_exact_size(PICTURE, Sense::hover());
                let radius = CornerRadius::same(8);
                match picture {
                    Some(picture) => Image::new(picture).corner_radius(radius).paint_at(ui, area),
                    None => {
                        ui.painter().rect_filled(area, radius, LINE);
                    }
                }
            }
        });

        let width = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
        ui.painter().rect_filled(bar, 4.0, LINE);
        let at = |seconds: f64| bar.left() + bar.width() * (seconds / self.length) as f32;
        let start = self.starts[self.start].as_secs_f64();
        let kept = Rect::from_x_y_ranges(at(start)..=at(self.end), bar.y_range());
        ui.painter().rect_filled(kept, 4.0, AMBER);

        ui.spacing_mut().slider_width = width - 130.0;
        ui.horizontal(|ui| {
            let label = ui.add_sized(vec2(40.0, 20.0), eframe::egui::Label::new("Start"));
            let starts = &self.starts;
            let slider = Slider::new(&mut self.start, 0..=starts.len() - 1)
                .custom_formatter(|i, _| time(starts[i as usize].as_secs_f64()))
                .custom_parser(|text| {
                    let wanted = seconds(text)?;
                    let i = starts.partition_point(|start| start.as_secs_f64() <= wanted);
                    Some(i.saturating_sub(1) as f64)
                });
            ui.add(slider).labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.add_sized(vec2(40.0, 20.0), eframe::egui::Label::new("End"));
            let slider = Slider::new(&mut self.end, 0.0..=self.length)
                .custom_formatter(|end, _| time(end))
                .custom_parser(seconds);
            ui.add(slider).labelled_by(label.id);
        });
        // The end wins, so that dragging it left moves the start along.
        self.end = self.end.clamp(SHORTEST, self.length);
        while self.start > 0 && self.starts[self.start].as_secs_f64() + SHORTEST > self.end {
            self.start -= 1;
        }

        let left = self.end - self.starts[self.start].as_secs_f64();
        ui.label(
            RichText::new(format!("The cut clip will be {} long", time(left)))
                .color(Color32::WHITE),
        );
        theme::note(
            ui,
            "If you replace the original, it goes to the Recycle Bin. No quality is lost, but a \
             clip can only start at certain points, about one each second.",
        );
    }

    /// Swaps the clips, if the person wants that. The old one goes first, so a
    /// failure leaves it as it is.
    fn finish(&self, saved: Saved, system: &dyn System, config: &Config) -> Result<(), String> {
        let Saved::Replacement(new, length) = saved else {
            return Ok(());
        };
        if let Err(error) = system.move_to_recycle_bin(&self.clip.files()) {
            let _ = fs::remove_file(new);
            return Err(format!(
                "The clip was not replaced, maybe because it is open in a player. {error}"
            ));
        }
        system
            .library(config)?
            .finish_replacement(&new, &self.clip, length)
            .map_err(|error| error.to_string())
    }

    /// Writes the cut clip in the background.
    fn save(&mut self, library: Library, replace: bool) {
        let (done, saving) = channel();
        let clip = self.clip.clone();
        let start = self.starts[self.start];
        let end = Duration::from_secs_f64(self.end);
        thread::spawn(move || {
            let _ = done.send(save(&library, &clip, start, end, replace));
        });
        self.saving = Some(saving);
    }
}

fn save(
    library: &Library,
    clip: &Clip,
    start: Duration,
    end: Duration,
    replace: bool,
) -> Result<Saved, String> {
    let movie = File::open(&clip.path)
        .map_err(lookback_mux::Error::from)
        .and_then(|file| Movie::read(file, start, end))
        .map_err(|error| error.to_string())?;

    let write = |path: &Path| {
        let mut file = BufWriter::new(File::create(path)?);
        write_mp4(&mut file, movie.as_video(), &movie.as_audio())?;
        file.flush()?;
        file.get_ref().sync_all()?;
        Ok::<(), lookback_mux::Error>(())
    };
    let length = movie.length().as_secs_f32();
    if replace {
        return library
            .write_replacement(clip, write)
            .map(|file| Saved::Replacement(file, length))
            .map_err(|error| error.to_string());
    }
    let mut details = clip.details.clone().ok_or("Lookback did not make this")?;
    details.length_seconds = length;
    details.favorite = false;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    details.saved_at = now.map_or(details.saved_at, |now| now.as_millis() as u64);
    library
        .save(&format!("{} cut", name(clip)), details, clip.bytes, write)
        .map(|_| Saved::NewClip)
        .map_err(|error| error.to_string())
}

/// Such as `1:02.5`.
fn time(seconds: f64) -> String {
    let tenths = (seconds * 10.0).round() as u64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// Understands `1:02.5` and `62.5`.
fn seconds(text: &str) -> Option<f64> {
    let (minutes, seconds) = text.trim().rsplit_once(':').unwrap_or(("0", text.trim()));
    let minutes: f64 = minutes.parse().ok()?;
    Some(minutes * 60.0 + seconds.parse::<f64>().ok()?)
}

/// Pictures of the first and last moment, made in the background.
struct Frames {
    pictures: [Option<TextureHandle>; 2],
    asked: [f64; 2],
    ask: Sender<(usize, f64)>,
    made: Receiver<(usize, Picture)>,
}

impl Frames {
    fn new(path: PathBuf, make: fn(&Path, Duration) -> Option<Picture>) -> Self {
        let (ask, asked) = channel::<(usize, f64)>();
        let (done, made) = channel();
        // The thread ends when the box, and with it `ask`, is gone.
        thread::spawn(move || {
            while let Ok(first) = asked.recv() {
                // Dragging asks for more than can be made. Only the newest
                // moment on each side still matters.
                let mut wanted = [None; 2];
                for (side, time) in std::iter::once(first).chain(asked.try_iter()) {
                    wanted[side] = Some(time);
                }
                for (side, time) in wanted.into_iter().enumerate() {
                    if let Some(time) = time
                        && let Some(picture) = make(&path, Duration::from_secs_f64(time))
                        && done.send((side, picture)).is_err()
                    {
                        return;
                    }
                }
            }
        });
        Self {
            pictures: [None, None],
            asked: [-1.0; 2],
            ask,
            made,
        }
    }

    fn ask(&mut self, times: [f64; 2], context: &Context) {
        for (side, time) in times.into_iter().enumerate() {
            if self.asked[side] != time {
                self.asked[side] = time;
                let _ = self.ask.send((side, time));
            }
        }
        for (side, picture) in self.made.try_iter() {
            let size = [picture.width, picture.height];
            let image = ColorImage::from_rgba_unmultiplied(size, &picture.rgba);
            let texture =
                context.load_texture(format!("cut {side}"), image, TextureOptions::LINEAR);
            self.pictures[side] = Some(texture);
        }
        // Look for new pictures.
        context.request_repaint_after(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_can_be_written_and_read() {
        assert_eq!(time(62.46), "1:02.5");
        assert_eq!(time(59.96), "1:00.0");
        assert_eq!(seconds("1:02.5"), Some(62.5));
        assert_eq!(seconds(" 7 "), Some(7.0));
        assert_eq!(seconds("soon"), None);
    }
}
