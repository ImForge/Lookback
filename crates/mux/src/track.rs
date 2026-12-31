use std::{borrow::Cow, ops::Range, time::Duration};

use lookback_buffer::Packet;

use crate::{
    Audio, Video,
    h264::{self, ParameterSets},
};

/// A track counts time in whole numbers of `1 / timescale` seconds. 90000 is
/// the usual choice for video, because common frame rates divide it evenly.
const VIDEO_TIMESCALE: u32 = 90_000;

/// For sound, one step per frame makes all times exact.
pub const SAMPLE_RATE: u32 = 48_000;

/// AAC always holds this many frames of sound per packet.
const FRAMES_PER_PACKET: u32 = 1024;

pub struct Track<'a> {
    pub format: Format<'a>,
    pub timescale: u32,
    pub samples: Vec<Sample<'a>>,
    pub chunks: Vec<Chunk>,
    /// How much to skip at the start, in this track's time steps.
    pub skip: u32,
}

pub enum Format<'a> {
    Video {
        width: u16,
        height: u16,
        sets: ParameterSets,
    },
    Audio {
        name: &'a str,
    },
}

/// One packet as it is stored in the file.
pub struct Sample<'a> {
    pub data: Cow<'a, [u8]>,
    pub duration: u32,
    pub keyframe: bool,
}

/// Samples that follow each other in the file.
pub struct Chunk {
    pub samples: Range<usize>,
    /// Where the chunk is, counted from the first chunk in the file.
    pub offset: u32,
}

impl<'a> Track<'a> {
    pub fn video(video: Video<'a>, sets: ParameterSets) -> Self {
        Self {
            format: Format::Video {
                width: video.width,
                height: video.height,
                sets,
            },
            timescale: VIDEO_TIMESCALE,
            samples: to_samples(
                video.packets,
                VIDEO_TIMESCALE,
                video.frame_duration,
                |data| h264::to_length_prefixed(data).into(),
            ),
            chunks: Vec::new(),
            skip: 0,
        }
    }

    pub fn audio(audio: &Audio<'a>, clip_start: Duration) -> Self {
        let last = Duration::from_secs(1) * FRAMES_PER_PACKET / SAMPLE_RATE;
        let early = clip_start.saturating_sub(audio.packets[0].time);
        Self {
            format: Format::Audio { name: audio.name },
            timescale: SAMPLE_RATE,
            samples: to_samples(audio.packets, SAMPLE_RATE, last, Cow::Borrowed),
            chunks: Vec::new(),
            skip: to_ticks(early, SAMPLE_RATE) as u32 + audio.encoder_delay,
        }
    }

    pub fn duration(&self) -> u32 {
        self.samples.iter().map(|sample| sample.duration).sum()
    }

    pub fn bytes(&self) -> usize {
        self.samples.iter().map(|sample| sample.data.len()).sum()
    }

    /// Which samples belong to each second of the clip.
    fn seconds(&self) -> Vec<(u32, Range<usize>)> {
        let mut seconds: Vec<(u32, Range<usize>)> = Vec::new();
        let mut time = 0;
        for (i, sample) in self.samples.iter().enumerate() {
            let second = time / self.timescale;
            match seconds.last_mut() {
                Some((last, samples)) if *last == second => samples.end = i + 1,
                _ => seconds.push((second, i..i + 1)),
            }
            time += sample.duration;
        }
        seconds
    }
}

/// Splits the tracks into chunks and decides where each one goes. Returns
/// `(track, chunk)` pairs in the order they must be written.
pub fn lay_out(tracks: &mut [Track]) -> Vec<(usize, usize)> {
    let mut parts: Vec<(u32, usize, Range<usize>)> = tracks
        .iter()
        .enumerate()
        .flat_map(|(track, t)| t.seconds().into_iter().map(move |(s, r)| (s, track, r)))
        .collect();
    parts.sort_by_key(|&(second, track, _)| (second, track));

    let mut offset = 0;
    parts
        .into_iter()
        .map(|(_, track, samples)| {
            let t = &mut tracks[track];
            let bytes: usize = t.samples[samples.clone()]
                .iter()
                .map(|s| s.data.len())
                .sum();
            t.chunks.push(Chunk { samples, offset });
            offset += bytes as u32;
            (track, t.chunks.len() - 1)
        })
        .collect()
}

fn to_samples<'a>(
    packets: &'a [Packet],
    timescale: u32,
    last_duration: Duration,
    convert: impl Fn(&'a [u8]) -> Cow<'a, [u8]>,
) -> Vec<Sample<'a>> {
    // Convert each moment, not each length, so rounding never adds up.
    let start = packets[0].time;
    let ticks = |time: Duration| to_ticks(time.saturating_sub(start), timescale);
    packets
        .iter()
        .enumerate()
        .map(|(i, packet)| {
            let end = match packets.get(i + 1) {
                Some(next) => next.time,
                None => packet.time + last_duration,
            };
            Sample {
                data: convert(&packet.data),
                duration: (ticks(end) - ticks(packet.time)) as u32,
                keyframe: packet.keyframe,
            }
        })
        .collect()
}

/// Rounded to the nearest step.
fn to_ticks(time: Duration, timescale: u32) -> u64 {
    ((time.as_nanos() * u128::from(timescale) + 500_000_000) / 1_000_000_000) as u64
}
