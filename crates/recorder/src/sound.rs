use std::{
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

use lookback_audio::{Capture, Source, Timeline};
use lookback_encode::AacEncoder;

use crate::{Result, Shared, clock::Clock};

/// How often to collect sound. Windows keeps 200 ms for us, so this leaves
/// plenty of room.
const COLLECT_EVERY: Duration = Duration::from_millis(20);

/// Sound can arrive this late. Only decide that a moment was silent after it.
const LATEST_ARRIVAL: Duration = Duration::from_millis(300);

/// How often to look for a new or changed device.
const CHECK_DEVICE_EVERY: Duration = Duration::from_secs(2);

/// Records one source until told to stop.
///
/// Problems with a device never end the recording. The track is silent until
/// the device works again or another one takes its place.
pub fn run(source: Source, track: usize, clock: Clock, shared: &Shared) -> Result<()> {
    let mut encoder = AacEncoder::new()?;
    let mut timeline = Timeline::default();
    let mut packets = Vec::new();
    let mut device = Device::new(source);

    while !shared.stop.load(Ordering::Relaxed) {
        device.read(clock, &mut timeline);
        timeline.silence_until(clock.now().saturating_sub(LATEST_ARRIVAL));
        while let Some(block) = timeline.next_block() {
            encoder.encode(block.time, &block.samples, &mut packets)?;
        }
        if !packets.is_empty() {
            let mut recording = shared.recording();
            for packet in packets.drain(..) {
                recording.sound[track].buffer.push(packet);
            }
        }
        thread::sleep(COLLECT_EVERY);
    }
    Ok(())
}

/// The default device, reopened whenever that is needed.
struct Device {
    source: Source,
    capture: Option<Capture>,
    checked: Instant,
    /// So the log gets one line per problem and not one every two seconds.
    reported: bool,
}

impl Device {
    fn new(source: Source) -> Self {
        let mut device = Self {
            source,
            capture: None,
            checked: Instant::now(),
            reported: false,
        };
        device.open();
        device
    }

    fn open(&mut self) {
        match Capture::start(self.source) {
            Ok(capture) => {
                tracing::info!(source = ?self.source, "recording sound");
                self.capture = Some(capture);
                self.reported = false;
            }
            Err(error) if !self.reported => {
                tracing::warn!(source = ?self.source, %error, "no sound device, trying again");
                self.reported = true;
            }
            Err(_) => {}
        }
    }

    fn read(&mut self, clock: Clock, timeline: &mut Timeline) {
        if self.checked.elapsed() >= CHECK_DEVICE_EVERY {
            self.checked = Instant::now();
            if self.capture.as_ref().is_none_or(Capture::is_outdated) {
                self.capture = None;
                self.open();
            }
        }

        let Some(capture) = &mut self.capture else {
            return;
        };
        let result = capture.read(|heard_at, samples| {
            if let Some(time) = clock.at_system_time(heard_at) {
                timeline.push(time, samples);
            }
        });
        if let Err(error) = result {
            tracing::warn!(source = ?self.source, %error, "sound device stopped");
            self.capture = None;
        }
    }
}
