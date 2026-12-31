use std::{
    sync::{atomic::Ordering, mpsc::Sender},
    time::{Duration, Instant},
};

use lookback_capture::{CaptureOptions, CaptureSession, Gpu, Target};
use lookback_encode::{MediaFoundation, VideoEncoder, VideoSettings};

use crate::{Result, Settings, Shared, clock::Clock, timers::PreciseTimers};

/// How long to wait for the window's first picture.
const FIRST_FRAME_LIMIT: Duration = Duration::from_secs(3);

/// Larger windows are scaled down to this, the most that every hardware H.264
/// encoder handles.
const MAX_SIZE: (u32, u32) = (3840, 2160);

/// How long a window must keep a new size before it counts. Resizing by hand
/// passes through many sizes.
const SIZE_SETTLES_AFTER: Duration = Duration::from_secs(3);

/// How often to look whether the picture is black, until it is not.
const LOOK_FOR_BLACK_EVERY: Duration = Duration::from_secs(2);

/// How long a picture must stay black before it counts. Games are often black
/// while they load.
const BLACK_AFTER: Duration = Duration::from_secs(30);

/// How long a picture must stand still, without a way to get another one,
/// before it counts.
const STUCK_AFTER: Duration = Duration::from_secs(10);

const REPORT_EVERY: Duration = Duration::from_secs(10);

/// Records until told to stop or until the window closes.
pub fn run(
    target: &Target,
    settings: &Settings,
    clock: Clock,
    shared: &Shared,
    ready: Sender<()>,
) -> Result<()> {
    let _timers = PreciseTimers::start();
    let gpu = Gpu::new()?;
    let options = CaptureOptions {
        cursor: settings.cursor,
    };
    let mut session = CaptureSession::start(&gpu, target, options)?;
    let mut frame = session.next_frame(FIRST_FRAME_LIMIT)?;

    let max_height = settings.max_height;
    let (width, height) = video_size(frame.width(), frame.height(), max_height);
    let mut encoder: Box<dyn VideoEncoder> = Box::new(MediaFoundation::new(
        &gpu,
        VideoSettings {
            width,
            height,
            fps: settings.fps,
            bits_per_second: settings.bits_per_second,
        },
    )?);
    tracing::info!(width, height, encoder = encoder.name(), "recording");
    {
        let mut recording = shared.recording();
        recording.width = width as u16;
        recording.height = height as u16;
    }
    let _ = ready.send(());

    // Windows only sends a picture when the window changes, but a video should
    // have a steady frame rate. So follow a clock, and when nothing changed,
    // encode the last picture again. That costs almost nothing.
    let mut number = frames_due(clock.now(), settings.fps);
    let mut packets = Vec::new();
    let mut right_size_at = Instant::now();
    let mut not_stuck_at = right_size_at;
    let mut stats = Stats::new(Instant::now());
    let started = Instant::now();
    let mut look_for_black = Some(started);
    let mut from_screen = false;
    let mut minimized = false;
    while !shared.stop.load(Ordering::Relaxed) && !session.is_closed() {
        let time = frame_time(number, settings.fps);
        clock.sleep_until(time);

        if let Some(newer) = session.latest_frame()? {
            frame = newer;
            stats.new_pictures += 1;
        }
        if session.is_from_screen() != from_screen {
            from_screen = !from_screen;
            tracing::info!(from_screen, "the game's window stood still in full screen");
        }
        if session.is_minimized() != minimized {
            minimized = !minimized;
            tracing::info!(minimized, "the game's window");
            shared.recording().pause.set(minimized);
        }
        let began = Instant::now();
        let (window_width, window_height) = session.size();
        if minimized || video_size(window_width, window_height, max_height) == (width, height) {
            right_size_at = began;
        }
        if !session.is_stuck() {
            not_stuck_at = began;
        }
        let stuck = began - not_stuck_at > STUCK_AFTER;
        shared.stuck.store(stuck, Ordering::Relaxed);
        let changed = began - right_size_at > SIZE_SETTLES_AFTER;
        shared.size_changed.store(changed, Ordering::Relaxed);

        if look_for_black.is_some_and(|at| began >= at) {
            let black = frame.is_black()?;
            look_for_black = black.then_some(began + LOOK_FOR_BLACK_EVERY);
            let long = began - started > BLACK_AFTER;
            shared.only_black.store(black && long, Ordering::Relaxed);
        }

        let accepted = encoder.encode(&frame, time, &mut packets)?;
        stats.add(began.elapsed(), accepted);
        store(&mut packets, encoder.as_ref(), shared);

        // When running late, skip frames instead of falling further behind.
        let due = frames_due(clock.now(), settings.fps);
        stats.skipped += due.saturating_sub(number + 1);
        number = due.max(number + 1);
        stats.report(shared);
    }

    encoder.finish(&mut packets)?;
    store(&mut packets, encoder.as_ref(), shared);
    Ok(())
}

fn store(packets: &mut Vec<lookback_buffer::Packet>, encoder: &dyn VideoEncoder, shared: &Shared) {
    if packets.is_empty() {
        return;
    }
    let mut recording = shared.recording();
    if recording.parameter_sets.is_empty() {
        recording.parameter_sets = encoder.parameter_sets();
    }
    for packet in packets.drain(..) {
        recording.push(0, packet);
    }
}

/// When frame `number` is shown, counted from the start.
fn frame_time(number: u64, fps: u32) -> Duration {
    Duration::from_nanos(number * 1_000_000_000 / u64::from(fps))
}

/// The number of the frame that should be on screen after `elapsed`.
fn frames_due(elapsed: Duration, fps: u32) -> u64 {
    (elapsed.as_nanos() * u128::from(fps) / 1_000_000_000) as u64
}

/// Shrinks to `max_height` and [`MAX_SIZE`] if needed, and rounds down to even
/// numbers.
fn video_size(width: u32, height: u32, max_height: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width.max(2)), u64::from(height.max(2)));
    let (max_w, max_h) = (u64::from(MAX_SIZE.0), u64::from(MAX_SIZE.1.min(max_height)));
    let (w, h) = if w <= max_w && h <= max_h {
        (w, h)
    } else if w * max_h > max_w * h {
        (max_w, h * max_w / w)
    } else {
        (w * max_h / h, max_h)
    };
    ((w.max(2) & !1) as u32, (h.max(2) & !1) as u32)
}

/// Numbers for the log. Skipped frames and slow encoding are the first signs
/// of a performance problem.
struct Stats {
    since: Instant,
    encoded: u64,
    /// The others show the same picture again.
    new_pictures: u64,
    skipped: u64,
    slowest: Duration,
}

impl Stats {
    fn new(since: Instant) -> Self {
        Self {
            since,
            encoded: 0,
            new_pictures: 0,
            skipped: 0,
            slowest: Duration::ZERO,
        }
    }

    fn add(&mut self, took: Duration, accepted: bool) {
        match accepted {
            true => self.encoded += 1,
            false => self.skipped += 1,
        }
        self.slowest = self.slowest.max(took);
    }

    fn report(&mut self, shared: &Shared) {
        if self.since.elapsed() < REPORT_EVERY {
            return;
        }
        tracing::info!(
            encoded = self.encoded,
            new_pictures = self.new_pictures,
            skipped = self.skipped,
            slowest_ms = self.slowest.as_millis(),
            buffer_mb = shared.recording().buffer.bytes() / 1_000_000,
            "last 10 seconds"
        );
        if self.skipped * 10 > self.encoded {
            tracing::warn!("this PC cannot keep up, so clips will not be smooth");
        }
        *self = Self::new(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_clock_never_drifts() {
        // One hour in, frame times are still exact to the nanosecond.
        assert_eq!(frame_time(60 * 3600, 60), Duration::from_secs(3600));
        assert_eq!(frames_due(Duration::from_secs(3600), 60), 60 * 3600);
        assert_eq!(frames_due(Duration::from_millis(16), 60), 0);
        assert_eq!(frames_due(Duration::from_millis(17), 60), 1);
    }

    #[test]
    fn video_size_is_even_and_within_limits() {
        assert_eq!(video_size(1921, 1081, 2160), (1920, 1080));
        assert_eq!(video_size(5120, 1440, 2160), (3840, 1080));
        assert_eq!(video_size(1440, 5120, 9999), (606, 2160));
        assert_eq!(video_size(1, 1, 2160), (2, 2));
        assert_eq!(video_size(2560, 1440, 1080), (1920, 1080));
        assert_eq!(video_size(3440, 1440, 1080), (2580, 1080));
        assert_eq!(video_size(1280, 720, 1080), (1280, 720));
    }
}
