use std::{
    sync::{Mutex, MutexGuard, PoisonError, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use lookback_audio::{Capture, Mixer, Source, Timeline};
use lookback_buffer::Packet;
use lookback_detect::voice_chat;
use lookback_encode::AacEncoder;

use crate::{Result, Shared, clock::Clock};

/// How often to collect sound. Windows keeps 200 ms for us, so this leaves
/// plenty of room.
const COLLECT_EVERY: Duration = Duration::from_millis(20);

/// Sound can arrive this late. Only decide that a moment was silent after it.
const LATEST_ARRIVAL: Duration = Duration::from_millis(300);

/// How often to look for a new or changed device.
const CHECK_DEVICE_EVERY: Duration = Duration::from_secs(2);

/// What ends up on one sound track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    /// The PC's sound and the microphone together.
    Everything,
    PcSound,
    Microphone,
    VoiceChat,
    /// Everything except voice chat.
    Rest,
}

impl Track {
    /// Its place in the mix of [`Track::Everything`].
    fn mixer_input(self) -> Option<usize> {
        match self {
            Self::PcSound => Some(0),
            Self::Microphone => Some(1),
            _ => None,
        }
    }

    /// Where to find this sound right now. `None` if there is nothing to
    /// record, which happens when no voice chat app is open.
    fn source(self) -> Option<Source> {
        match self {
            Self::Everything => None,
            Self::PcSound => Some(Source::PcSound),
            Self::Microphone => Some(Source::Microphone),
            Self::VoiceChat => voice_chat().map(Source::Program),
            // Without such an app, leave out Lookback's own short sounds.
            Self::Rest => Some(Source::AllExcept(
                voice_chat().unwrap_or(std::process::id()),
            )),
        }
    }
}

/// Records one track until told to stop.
///
/// Problems with a device never end the recording. The track is silent until
/// the device works again or another one takes its place.
///
/// `mixer` is there if a track of [`Track::Everything`] is recorded too.
pub fn run(
    track: Track,
    place: usize,
    clock: Clock,
    shared: &Shared,
    mixer: Option<&Mutex<Mixer>>,
) -> Result<()> {
    if let (Track::Everything, Some(mixer)) = (track, mixer) {
        return run_mix(place, shared, mixer);
    }
    let mixer = track.mixer_input().zip(mixer);
    let mut encoder = AacEncoder::new()?;
    let mut timeline = Timeline::default();
    let mut packets = Vec::new();
    let mut device = Device::new(track);

    while !shared.stop.load(Ordering::Relaxed) {
        let volume = match track {
            Track::Microphone => shared.microphone_volume.load(Ordering::Relaxed),
            _ => 100,
        };
        device.read(clock, volume, &mut timeline);
        timeline.silence_until(clock.now().saturating_sub(LATEST_ARRIVAL));
        while let Some(block) = timeline.next_block() {
            if let Some((input, mixer)) = mixer {
                lock(mixer).add(input, &block);
            }
            encoder.encode(block.time, &block.samples, &mut packets)?;
        }
        store(&mut packets, place, shared);
        thread::sleep(COLLECT_EVERY);
    }
    Ok(())
}

/// Records what the threads of the other tracks put into the mixer.
fn run_mix(place: usize, shared: &Shared, mixer: &Mutex<Mixer>) -> Result<()> {
    let mut encoder = AacEncoder::new()?;
    let mut packets = Vec::new();
    while !shared.stop.load(Ordering::Relaxed) {
        // Compressing takes a moment, so the others do not wait for that.
        let blocks: Vec<_> = {
            let mut mixer = lock(mixer);
            std::iter::from_fn(|| mixer.next_block()).collect()
        };
        for block in blocks {
            encoder.encode(block.time, &block.samples, &mut packets)?;
        }
        store(&mut packets, place, shared);
        thread::sleep(COLLECT_EVERY);
    }
    Ok(())
}

fn lock(mixer: &Mutex<Mixer>) -> MutexGuard<'_, Mixer> {
    mixer.lock().unwrap_or_else(PoisonError::into_inner)
}

fn store(packets: &mut Vec<Packet>, place: usize, shared: &Shared) {
    if packets.is_empty() {
        return;
    }
    let mut recording = shared.recording();
    for packet in packets.drain(..) {
        // Track 0 is the video.
        recording.push(place + 1, packet);
    }
}

/// The device or program to record, reopened whenever that is needed.
struct Device {
    track: Track,
    /// Where `capture` gets its sound.
    source: Option<Source>,
    capture: Option<Capture>,
    checked: Instant,
    /// So the log gets one line per problem and not one every two seconds.
    reported: bool,
}

impl Device {
    fn new(track: Track) -> Self {
        let mut device = Self {
            track,
            source: track.source(),
            capture: None,
            checked: Instant::now(),
            reported: false,
        };
        device.open();
        device
    }

    fn open(&mut self) {
        let Some(source) = self.source else {
            return;
        };
        match Capture::start(source) {
            Ok(capture) => {
                tracing::info!(track = ?self.track, "recording sound");
                self.capture = Some(capture);
                self.reported = false;
            }
            Err(error) if !self.reported => {
                tracing::warn!(track = ?self.track, %error, "no sound device, trying again");
                self.reported = true;
            }
            Err(_) => {}
        }
    }

    fn read(&mut self, clock: Clock, volume: u32, timeline: &mut Timeline) {
        if self.checked.elapsed() >= CHECK_DEVICE_EVERY {
            self.checked = Instant::now();
            let source = self.track.source();
            let moved = source != self.source;
            if moved || self.capture.as_ref().is_none_or(Capture::is_outdated) {
                self.source = source;
                self.capture = None;
                self.open();
            }
        }

        let Some(capture) = &mut self.capture else {
            return;
        };
        let result = capture.read(|heard_at, samples| {
            let Some(time) = clock.at_system_time(heard_at) else {
                return;
            };
            if volume == 100 {
                timeline.push(time, samples);
            } else {
                timeline.push(time, &with_volume(samples, volume));
            }
        });
        if let Err(error) = result {
            tracing::warn!(track = ?self.track, %error, "sound device stopped");
            self.capture = None;
        }
    }
}

fn with_volume(samples: &[i16], percent: u32) -> Vec<i16> {
    let louder = |sample: &i16| {
        let sample = i64::from(*sample) * i64::from(percent) / 100;
        // Too loud becomes as loud as possible.
        sample.clamp(i16::MIN.into(), i16::MAX.into()) as i16
    };
    samples.iter().map(louder).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_never_wraps_around() {
        let samples = [100, -100, 20_000, i16::MIN];
        assert_eq!(with_volume(&samples, 0), [0; 4]);
        assert_eq!(with_volume(&samples, 50), [50, -50, 10_000, -16_384]);
        assert_eq!(with_volume(&samples, 400), [400, -400, i16::MAX, i16::MIN]);
    }
}
