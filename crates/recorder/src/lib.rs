//! Records a window or a screen, and its sound, into memory and saves clips from it.
//!
//! A thread in the background repeats three steps for every frame: take the
//! newest picture of the window, encode it, and put the result in the ring
//! buffer. Each sound source has a thread of its own that does the same. Saving a
//! clip only copies packets out of that buffer, so recording never stops for it.
#![cfg(windows)]

mod clock;
mod pipeline;
mod session;
mod sound;
mod timers;

use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use clock::Clock;
pub use lookback_audio::{CHAT_VOICE, GAME_VOICE, Record, Talk, Voice};
use lookback_audio::{Mixer, Part};
use lookback_buffer::{Packet, Pause, RingBuffer};
use lookback_capture::Target;
use lookback_mux::{Audio, SessionFormat, Video};
pub use session::SessionEnd;
use session::{Feed, Session};
use sound::Track;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Capture(#[from] lookback_capture::Error),

    #[error(transparent)]
    Encode(#[from] lookback_encode::Error),

    #[error(transparent)]
    Save(#[from] lookback_mux::Error),

    #[error("nothing has been recorded yet")]
    NothingYet,

    #[error("the recording stopped unexpectedly")]
    Crashed,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone)]
pub struct Settings {
    /// The longest clip that can be saved. Longer needs more memory.
    pub length: Duration,
    /// The most memory for video. If this runs out, clips are shorter. Sound
    /// needs very little and does not count.
    pub max_bytes: usize,
    pub fps: u32,
    pub bits_per_second: u32,
    /// Taller pictures are made smaller.
    pub max_height: u32,
    pub cursor: bool,
    /// Record everything that plays on the PC.
    pub pc_sound: bool,
    /// Record the microphone. Together with `pc_sound`, the first track has
    /// both, and each also gets a track of its own.
    pub microphone: bool,
    /// Its name in Windows. Empty for the one that Windows uses.
    pub microphone_name: String,
    /// When the microphone is recorded, and on which tracks.
    pub voice: Voice,
    /// Take noise out of the microphone.
    pub reduce_noise: bool,
    /// Record voice chat apps as a track of their own, and everything except
    /// them as another one.
    pub voice_chat: bool,
}

/// Sound is kept this much longer than video, because a clip's video can start
/// a little early to reach a keyframe.
const EXTRA_SOUND: Duration = Duration::from_secs(3);

/// The name of the track that has the PC's sound and the microphone together.
pub const EVERYTHING: &str = "Everything";

/// The last moments, taken out of memory but not on disk yet.
pub struct Clip {
    video: Vec<Packet>,
    sound: Vec<(&'static str, Vec<Packet>)>,
    width: u16,
    height: u16,
    parameter_sets: Vec<u8>,
    frame_duration: Duration,
}

impl Clip {
    pub fn length(&self) -> Duration {
        match (self.video.first(), self.video.last()) {
            (Some(first), Some(last)) => last.time - first.time + self.frame_duration,
            _ => Duration::ZERO,
        }
    }

    /// The most bytes that [`write`](Self::write) can produce. The real number
    /// is slightly lower.
    pub fn max_bytes(&self) -> u64 {
        // Per packet: entries in the index, and unit lengths that take a byte
        // more than the start codes they replace.
        const PER_PACKET: usize = 64;
        const FIXED: usize = 8192;
        let packets = self.sound.iter().flat_map(|(_, packets)| packets);
        let packets = self.video.iter().chain(packets);
        (FIXED + packets.map(|p| p.data.len() + PER_PACKET).sum::<usize>()) as u64
    }

    /// Writes the clip as an MP4, and waits until it is safely on the disk.
    pub fn write(&self, path: &Path) -> Result<()> {
        let video = Video {
            packets: &self.video,
            width: self.width,
            height: self.height,
            frame_duration: self.frame_duration,
            parameter_sets: &self.parameter_sets,
        };
        let sound: Vec<Audio> = self
            .sound
            .iter()
            .map(|(name, packets)| Audio { packets, name })
            .collect();
        let write = || -> std::result::Result<(), lookback_mux::Error> {
            let mut file = BufWriter::new(File::create(path)?);
            lookback_mux::write_mp4(&mut file, video, &sound)?;
            file.flush()?;
            file.get_ref().sync_all()?;
            Ok(())
        };
        Ok(write()?)
    }
}

/// A recording in progress. It stops when this is dropped.
pub struct Recorder {
    settings: Settings,
    shared: Arc<Shared>,
    video: Option<JoinHandle<Result<()>>>,
    sound: Vec<JoinHandle<()>>,
    session: Option<Session>,
}

/// What the recording thread and the rest of the app both use.
struct Shared {
    recording: Mutex<Recording>,
    stop: AtomicBool,
    size_changed: AtomicBool,
    only_black: AtomicBool,
    stuck: AtomicBool,
    /// In percent.
    microphone_volume: AtomicU32,
    microphone: String,
    voice: Voice,
    reduce_noise: bool,
}

struct Recording {
    buffer: RingBuffer,
    width: u16,
    height: u16,
    parameter_sets: Vec<u8>,
    sound: Vec<SoundTrack>,
    pause: Pause,
    /// Gets every packet too while a session is written to the disk.
    session: Option<Feed>,
}

impl Recording {
    /// Stores a packet in memory, and in the session if there is one. Track 0
    /// is the video.
    ///
    /// The time that the window is minimized is left out.
    fn push(&mut self, track: usize, packet: Packet) {
        let mut ready = Vec::new();
        self.pause
            .push(track, packet, |track, packet| ready.push((track, packet)));
        for (track, packet) in ready {
            self.keep(track, packet);
        }
    }

    fn keep(&mut self, track: usize, packet: Packet) {
        if self
            .session
            .as_ref()
            .is_some_and(|session| !session.push(track, &packet))
        {
            self.session = None;
        }
        match track {
            0 => self.buffer.push(packet),
            track => self.sound[track - 1].buffer.push(packet),
        }
    }
}

struct SoundTrack {
    name: &'static str,
    buffer: RingBuffer,
}

impl Shared {
    fn recording(&self) -> MutexGuard<'_, Recording> {
        // If the other thread crashed, the packets it stored are still good.
        self.recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts a thread for one source of sound.
fn record_sound(
    track: Track,
    shared: &Arc<Shared>,
    mixer: &Option<Arc<Mutex<Mixer>>>,
    run: impl FnOnce(&Shared, Option<&Mutex<Mixer>>) -> Result<()> + Send + 'static,
) -> JoinHandle<()> {
    let (shared, mixer) = (shared.clone(), mixer.clone());
    thread::spawn(move || {
        // Video without sound is better than no video.
        if let Err(error) = run(&shared, mixer.as_deref()) {
            tracing::error!(?track, %error, "recording without this sound");
        }
    })
}

impl Recorder {
    /// Starts recording. Returns once capture and video encoding both work.
    pub fn start(target: &Target, settings: Settings) -> Result<Self> {
        // Most players only play the first sound track, so that one has
        // everything. The separate ones are for video editors.
        let mix = settings.pc_sound && settings.microphone;
        let mixer = mix.then(|| Arc::new(Mutex::new(Mixer::default())));
        let voice: &[_] = match settings.microphone {
            true => settings.voice.tracks(),
            false => &[],
        };
        // Without the PC's sound, there is nothing to mix the voice with.
        let whole_voice = !mix && voice.len() > 1;
        let microphone = |&(part, name)| (Track::Microphone(part), name);
        let tracks: Vec<(Track, &str)> = [
            (mix, Track::Everything, EVERYTHING),
            (whole_voice, Track::Microphone(Part::All), EVERYTHING),
            (settings.pc_sound, Track::PcSound, "PC sound"),
        ]
        .into_iter()
        .filter(|(wanted, ..)| *wanted)
        .map(|(_, track, name)| (track, name))
        .chain(voice.iter().map(microphone))
        .chain(
            settings
                .voice_chat
                .then_some((Track::VoiceChat, "Voice chat")),
        )
        .chain(
            settings
                .voice_chat
                .then_some((Track::Rest, "Without voice chat")),
        )
        .collect();

        let shared = Arc::new(Shared {
            recording: Mutex::new(Recording {
                buffer: RingBuffer::new(settings.length, settings.max_bytes),
                width: 0,
                height: 0,
                parameter_sets: Vec::new(),
                sound: tracks
                    .iter()
                    .map(|&(_, name)| SoundTrack {
                        name,
                        buffer: RingBuffer::new(settings.length + EXTRA_SOUND, usize::MAX),
                    })
                    .collect(),
                pause: Pause::default(),
                session: None,
            }),
            stop: AtomicBool::new(false),
            size_changed: AtomicBool::new(false),
            only_black: AtomicBool::new(false),
            stuck: AtomicBool::new(false),
            microphone_volume: AtomicU32::new(100),
            microphone: settings.microphone_name.clone(),
            voice: settings.voice.clone(),
            reduce_noise: settings.reduce_noise,
        });

        let clock = Clock::start();
        let (ready, started) = mpsc::channel();
        let video = thread::spawn({
            let shared = shared.clone();
            let target = target.clone();
            let settings = settings.clone();
            move || {
                pipeline::run(&target, &settings, clock, &shared, ready)
                    .inspect_err(|error| tracing::error!(%error, "recording stopped"))
            }
        });
        // One thread reads the microphone for all of its tracks.
        let mut parts = Vec::new();
        let mut sound = Vec::new();
        for (place, (track, _)) in tracks.into_iter().enumerate() {
            if let Track::Microphone(part) = track {
                parts.push((part, place));
                continue;
            }
            sound.push(record_sound(
                track,
                &shared,
                &mixer,
                move |shared, mixer| sound::run(track, place, clock, shared, mixer),
            ));
        }
        if !parts.is_empty() {
            let track = Track::Microphone(Part::All);
            sound.push(record_sound(
                track,
                &shared,
                &mixer,
                move |shared, mixer| sound::run_microphone(&parts, clock, shared, mixer),
            ));
        }

        let mut recorder = Self {
            settings,
            shared,
            video: Some(video),
            sound,
            session: None,
        };
        // The channel closes without a message if the thread fails to start.
        if started.recv().is_err() {
            recorder.join()?;
            return Err(Error::Crashed);
        }
        Ok(recorder)
    }

    /// False once the window has closed or recording has failed. Clips can
    /// still be saved after that.
    pub fn is_running(&self) -> bool {
        self.video.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Whether the window has had another size than the video for a while.
    ///
    /// The video keeps its size and scales the picture to fit. That is fine for
    /// a short change, but games often start in a tiny window. A new recording
    /// gets the right size.
    pub fn size_changed(&self) -> bool {
        self.shared.size_changed.load(Ordering::Relaxed)
    }

    /// Whether the window has only shown black for a while since recording
    /// started. Games in exclusive full screen can look like that to Windows'
    /// capture.
    pub fn only_black(&self) -> bool {
        self.shared.only_black.load(Ordering::Relaxed)
    }

    /// Whether the game is in full screen in a way that no picture can be had
    /// of it, so that clips show the same picture all the time.
    pub fn is_stuck(&self) -> bool {
        self.shared.stuck.load(Ordering::Relaxed)
    }

    /// How loud the microphone gets from now on, in percent. Zero is silent.
    pub fn set_microphone_volume(&self, percent: u32) {
        self.shared
            .microphone_volume
            .store(percent, Ordering::Relaxed);
    }

    /// Takes the last moments out of memory, up to [`Settings::length`]. This
    /// is quick, and recording goes on. Returns `None` if nothing has been
    /// recorded yet.
    pub fn clip(&self, length: Duration) -> Option<Clip> {
        let recording = self.shared.recording();
        let video = recording.buffer.clip(length);
        let start = video.first()?.time;
        Some(Clip {
            sound: recording
                .sound
                .iter()
                .map(|track| (track.name, track.buffer.clip_from(start)))
                .collect(),
            video,
            width: recording.width,
            height: recording.height,
            parameter_sets: recording.parameter_sets.clone(),
            frame_duration: Duration::from_secs(1) / self.settings.fps,
        })
    }

    /// Starts to write everything to a new file at `path`, until
    /// [`stop_session`](Self::stop_session) or until it takes `max_bytes`.
    pub fn start_session(&mut self, path: &Path, max_bytes: u64) -> Result<()> {
        if self.session.is_some() {
            self.stop_session().transpose()?;
        }
        // Holding the lock makes sure that no packet is missed or there twice.
        let mut recording = self.shared.recording();
        // Begins with the last keyframe, less than a second ago.
        let video = recording.buffer.clip(Duration::ZERO);
        let first = video.first().ok_or(Error::NothingYet)?;
        let names = recording.sound.iter().map(|track| track.name.to_owned());
        let format = SessionFormat {
            width: recording.width,
            height: recording.height,
            frame_duration: Duration::from_secs(1) / self.settings.fps,
            parameter_sets: recording.parameter_sets.clone(),
            sound: names.collect(),
        };
        let (session, feed) = Session::start(path, format, first, max_bytes)?;
        for (track, sound) in (1..).zip(&recording.sound) {
            for packet in sound.buffer.clip_from(first.time) {
                feed.push(track, &packet);
            }
        }
        for packet in &video {
            feed.push(0, packet);
        }
        recording.session = Some(feed);
        drop(recording);
        self.session = Some(session);
        Ok(())
    }

    /// Whether a session is being written. It can also end by itself.
    pub fn is_session_running(&self) -> bool {
        self.session.as_ref().is_some_and(Session::is_running)
    }

    /// Ends the session and waits until its file is complete. `None` if there
    /// was none.
    pub fn stop_session(&mut self) -> Option<Result<SessionEnd>> {
        self.shared.recording().session = None;
        self.session.take().map(Session::join)
    }

    /// Stops recording and reports what went wrong, if anything did.
    pub fn stop(mut self) -> Result<()> {
        self.join()
    }

    fn join(&mut self) -> Result<()> {
        self.shared.stop.store(true, Ordering::Relaxed);
        for thread in self.sound.drain(..) {
            let _ = thread.join();
        }
        let result = match self.video.take() {
            Some(thread) => thread.join().unwrap_or(Err(Error::Crashed)),
            None => Ok(()),
        };
        let _ = self.stop_session();
        result
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.join();
    }
}
