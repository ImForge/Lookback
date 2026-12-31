//! Records a window into memory and saves clips from it.
//!
//! A thread in the background repeats three steps for every frame: take the
//! newest picture of the window, encode it, and put the result in the ring
//! buffer. Saving a clip only copies packets out of that buffer, so recording
//! never stops for it.
#![cfg(windows)]

mod pipeline;

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use lookback_buffer::RingBuffer;
use lookback_capture::WindowInfo;
use lookback_mux::VideoInfo;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Capture(#[from] lookback_capture::Error),

    #[error(transparent)]
    Encode(#[from] lookback_encode::Error),

    #[error(transparent)]
    Save(#[from] lookback_mux::Error),

    #[error("the recording stopped unexpectedly")]
    Crashed,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    /// The longest clip that can be saved. Longer needs more memory.
    pub length: Duration,
    pub fps: u32,
    pub bits_per_second: u32,
    pub cursor: bool,
}

/// What was saved.
#[derive(Debug, Clone, Copy)]
pub struct Clip {
    pub length: Duration,
    pub bytes: u64,
}

/// A recording in progress. It stops when this is dropped.
pub struct Recorder {
    settings: Settings,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Result<()>>>,
}

/// What the recording thread and the rest of the app both use.
struct Shared {
    recording: Mutex<Recording>,
    stop: AtomicBool,
}

struct Recording {
    buffer: RingBuffer,
    width: u16,
    height: u16,
    parameter_sets: Vec<u8>,
}

impl Shared {
    fn recording(&self) -> MutexGuard<'_, Recording> {
        // If the other thread crashed, the packets it stored are still good.
        self.recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Recorder {
    /// Starts recording. Returns once capture and encoding both work.
    pub fn start(window: &WindowInfo, settings: Settings) -> Result<Self> {
        let shared = Arc::new(Shared {
            recording: Mutex::new(Recording {
                buffer: RingBuffer::new(settings.length),
                width: 0,
                height: 0,
                parameter_sets: Vec::new(),
            }),
            stop: AtomicBool::new(false),
        });

        let (ready, started) = mpsc::channel();
        let thread = thread::spawn({
            let shared = shared.clone();
            let window = window.clone();
            move || pipeline::run(&window, settings, &shared, ready)
        });
        let mut recorder = Self {
            settings,
            shared,
            thread: Some(thread),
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
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Saves the last [`Settings::length`] to an MP4 file.
    ///
    /// The file is written under a temporary name and renamed when complete,
    /// so a crash or a full disk never leaves a broken clip behind.
    pub fn save_clip(&self, path: &Path) -> Result<Clip> {
        // Hold the lock only while taking the packets, not while writing.
        let (packets, width, height, parameter_sets) = {
            let recording = self.shared.recording();
            (
                recording.buffer.clip(self.settings.length),
                recording.width,
                recording.height,
                recording.parameter_sets.clone(),
            )
        };
        let info = VideoInfo {
            width,
            height,
            frame_duration: Duration::from_secs(1) / self.settings.fps,
            parameter_sets: &parameter_sets,
        };
        let (Some(first), Some(last)) = (packets.first(), packets.last()) else {
            return Err(lookback_mux::Error::Empty.into());
        };
        let length = last.time - first.time + info.frame_duration;

        let unfinished = path.with_extension("mp4.part");
        let write = || -> std::result::Result<Clip, lookback_mux::Error> {
            let mut file = BufWriter::new(File::create(&unfinished)?);
            lookback_mux::write_mp4(&mut file, info, &packets)?;
            file.flush()?;
            file.get_ref().sync_all()?;
            let bytes = file.get_ref().metadata()?.len();
            drop(file);
            fs::rename(&unfinished, path)?;
            Ok(Clip { length, bytes })
        };
        let clip = write().inspect_err(|_| {
            let _ = fs::remove_file(&unfinished);
        })?;
        Ok(clip)
    }

    /// Stops recording and reports what went wrong, if anything did.
    pub fn stop(mut self) -> Result<()> {
        self.join()
    }

    fn join(&mut self) -> Result<()> {
        self.shared.stop.store(true, Ordering::Relaxed);
        match self.thread.take() {
            Some(thread) => thread.join().unwrap_or(Err(Error::Crashed)),
            None => Ok(()),
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.join();
    }
}
