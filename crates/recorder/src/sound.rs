use std::{
    sync::{Mutex, MutexGuard, PoisonError, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use lookback_audio::{Block, Capture, Denoiser, Listeners, Mixer, Part, Source, Timeline, fade};
use lookback_buffer::Packet;
use lookback_detect::voice_chat;
use lookback_encode::AacEncoder;

use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use crate::{Result, Shared, clock::Clock};

/// How often to collect sound. Windows keeps 200 ms for us, so this leaves
/// plenty of room.
const COLLECT_EVERY: Duration = Duration::from_millis(20);

/// Sound can arrive this late. Only decide that a moment was silent after it.
const LATEST_ARRIVAL: Duration = Duration::from_millis(300);

/// How often to look for a new or changed device.
const CHECK_DEVICE_EVERY: Duration = Duration::from_secs(2);

/// The places in the mix of [`Track::Everything`].
const PC_SOUND: usize = 0;
const MICROPHONE: usize = 1;

/// What ends up on one sound track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    /// The PC's sound and the microphone together.
    Everything,
    PcSound,
    /// All of the voice, or only what was said in one place.
    Microphone(Part),
    VoiceChat,
    /// Everything except voice chat.
    Rest,
}

impl Track {
    /// Its place in the mix of [`Track::Everything`].
    fn mixer_input(self) -> Option<usize> {
        match self {
            Self::PcSound => Some(PC_SOUND),
            _ => None,
        }
    }

    /// Where to find this sound right now. `None` if there is nothing to
    /// record, which happens when no voice chat app is open.
    fn source(self, microphone: &str) -> Option<Source> {
        match self {
            Self::Everything => None,
            Self::PcSound => Some(Source::PcSound),
            Self::Microphone(_) => Some(Source::Microphone(microphone.to_owned())),
            Self::VoiceChat => voice_chat().map(Source::Program),
            // Without such an app, leave out Lookback's own short sounds.
            Self::Rest => Some(Source::AllExcept(
                voice_chat().unwrap_or(std::process::id()),
            )),
        }
    }
}

/// Records one track until told to stop. The microphone has
/// [`run_microphone`].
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
    let mut device = Device::new(track, &shared.microphone);

    while !shared.stop.load(Ordering::Relaxed) {
        device.read(clock, &mut timeline);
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

/// Records the microphone until told to stop, on one track or more. `parts`
/// says what is on each of them, and the place of the track.
///
/// It is only opened once, and noise is taken out before the voice is divided,
/// so that more tracks hardly cost anything.
pub fn run_microphone(
    parts: &[(Part, usize)],
    clock: Clock,
    shared: &Shared,
    mixer: Option<&Mutex<Mixer>>,
) -> Result<()> {
    let mut device = Device::new(Track::Microphone(Part::All), &shared.microphone);
    let mut timeline = Timeline::default();
    let mut denoiser = shared.reduce_noise.then(Denoiser::default);
    let mut listeners = Listeners::new(&shared.voice);
    let mut tracks = Vec::new();
    for &(part, place) in parts {
        tracks.push((VoiceTrack::new(part), place, AacEncoder::new()?));
    }
    let mut mixed = VoiceTrack::new(Part::All);
    let mut packets = Vec::new();

    while !shared.stop.load(Ordering::Relaxed) {
        listeners.look(clock.now(), is_held);
        device.read(clock, &mut timeline);
        timeline.silence_until(clock.now().saturating_sub(LATEST_ARRIVAL));
        let volume = shared.microphone_volume.load(Ordering::Relaxed) as f32 / 100.0;
        while let Some(block) = match &mut denoiser {
            Some(denoiser) => {
                while let Some(block) = timeline.next_block() {
                    denoiser.add(&block);
                }
                denoiser.next_block()
            }
            None => timeline.next_block(),
        } {
            if let Some(mixer) = mixer {
                let block = mixed.take(&block, &mut listeners, volume);
                lock(mixer).add(MICROPHONE, &block);
            }
            for (track, place, encoder) in &mut tracks {
                let block = track.take(&block, &mut listeners, volume);
                encoder.encode(block.time, &block.samples, &mut packets)?;
                store(&mut packets, *place, shared);
            }
        }
        thread::sleep(COLLECT_EVERY);
    }
    Ok(())
}

/// One part of the voice.
struct VoiceTrack {
    part: Part,
    /// How loud it was at the end of the last block.
    volume: f32,
}

impl VoiceTrack {
    fn new(part: Part) -> Self {
        Self { part, volume: 0.0 }
    }

    /// The block as it is on this track, which is silent if the person talked
    /// to somebody else.
    fn take(&mut self, block: &Block, listeners: &mut Listeners, volume: f32) -> Block {
        let volume = match listeners.heard(block, self.part) {
            true => volume,
            false => 0.0,
        };
        let before = std::mem::replace(&mut self.volume, volume);
        fade(block, before, volume)
    }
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

/// Only looks whether the key is down. The game gets it as always.
fn is_held(key: u16) -> bool {
    // SAFETY: this accepts any number.
    let state = unsafe { GetAsyncKeyState(key.into()) };
    // The highest bit says that it is down right now.
    state < 0
}

/// The device or program to record, reopened whenever that is needed.
struct Device<'a> {
    track: Track,
    /// The name of the microphone to use.
    microphone: &'a str,
    /// Where `capture` gets its sound.
    source: Option<Source>,
    capture: Option<Capture>,
    checked: Instant,
    /// So the log gets one line per problem and not one every two seconds.
    reported: bool,
}

impl<'a> Device<'a> {
    fn new(track: Track, microphone: &'a str) -> Self {
        let mut device = Self {
            track,
            microphone,
            source: track.source(microphone),
            capture: None,
            checked: Instant::now(),
            reported: false,
        };
        device.open();
        device
    }

    fn open(&mut self) {
        let Some(source) = self.source.clone() else {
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

    fn read(&mut self, clock: Clock, timeline: &mut Timeline) {
        if self.checked.elapsed() >= CHECK_DEVICE_EVERY {
            self.checked = Instant::now();
            let source = self.track.source(self.microphone);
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
            if let Some(time) = clock.at_system_time(heard_at) {
                timeline.push(time, samples);
            }
        });
        if let Err(error) = result {
            tracing::warn!(track = ?self.track, %error, "sound device stopped");
            self.capture = None;
        }
    }
}
