//! Reads back the MP4 files that this crate writes, to cut or join them
//! without encoding anything again. Files from other programs can be laid out
//! in ways that this does not know, and give [`Error::Unknown`].

use std::{
    io::{Read, Seek, SeekFrom},
    ops::Range,
    time::Duration,
};

use lookback_buffer::Packet;

use crate::{Audio, Error, Video, track::to_ticks};

/// A clip that was taken apart again.
#[derive(Debug, PartialEq)]
pub struct Movie {
    pub video: Vec<Packet>,
    pub width: u16,
    pub height: u16,
    /// How long the last frame stays on screen.
    pub frame_duration: Duration,
    pub parameter_sets: Vec<u8>,
    /// The name and packets of each sound track.
    pub sound: Vec<(String, Vec<Packet>)>,
}

impl Movie {
    /// Takes a whole file apart.
    pub fn read(file: &[u8]) -> Result<Self, Error> {
        read(file).ok_or(Error::Unknown)
    }

    pub fn length(&self) -> Duration {
        match (self.video.first(), self.video.last()) {
            (Some(first), Some(last)) => last.time - first.time + self.frame_duration,
            _ => Duration::ZERO,
        }
    }

    /// Keeps only the part from `start` to `end`, counted from the start of the
    /// clip. A clip must begin on a keyframe, so it can begin up to a second
    /// earlier. Returns where it really begins.
    pub fn keep(&mut self, start: Duration, end: Duration) -> Duration {
        let Some(zero) = self.video.first().map(|packet| packet.time) else {
            return Duration::ZERO;
        };
        let (from, to) = (zero + start, zero + end);
        let first = self
            .video
            .iter()
            .rposition(|packet| packet.keyframe && packet.time <= from)
            .unwrap_or(0);
        let from = self.video[first].time;
        let mut i = 0;
        self.video.retain(|packet| {
            i += 1;
            // One frame always stays, so that there is a clip.
            i == first + 1 || (i > first && packet.time < to)
        });
        for (_, packets) in &mut self.sound {
            // The block that plays at the start began before it.
            let first = packets
                .iter()
                .rposition(|packet| packet.time <= from)
                .unwrap_or(0);
            packets.drain(..first);
            packets.retain(|packet| packet.time < to);
        }
        from - zero
    }

    pub fn as_video(&self) -> Video<'_> {
        Video {
            packets: &self.video,
            width: self.width,
            height: self.height,
            frame_duration: self.frame_duration,
            parameter_sets: &self.parameter_sets,
        }
    }

    pub fn as_audio(&self) -> Vec<Audio<'_>> {
        self.sound
            .iter()
            .map(|(name, packets)| Audio { packets, name })
            .collect()
    }
}

/// Where a clip can begin, how long it is and what sound it has.
#[derive(Debug, PartialEq)]
pub struct Starts {
    /// The time of each keyframe, counted from the start of the clip.
    pub times: Vec<Duration>,
    pub length: Duration,
    /// The names of the sound tracks.
    pub sound: Vec<String>,
}

impl Starts {
    /// Reads only the index of the file, which is small.
    pub fn read(mut file: impl Read + Seek) -> Result<Self, Error> {
        loop {
            let mut head = [0; 8];
            file.read_exact(&mut head)?;
            let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
            let size = u64::from(size).checked_sub(8).ok_or(Error::Unknown)?;
            if &head[4..] == b"moov" {
                let mut index = Vec::new();
                file.take(size).read_to_end(&mut index)?;
                return starts(&index).ok_or(Error::Unknown);
            }
            file.seek(SeekFrom::Current(size as i64))?;
        }
    }
}

fn starts(index: &[u8]) -> Option<Starts> {
    let tracks = tracks(index)?;
    let video = tracks.iter().find(|track| &track.kind == b"vide")?;
    let keyframes = video.samples.iter().filter(|sample| sample.keyframe);
    let last = video.samples.last()?;
    Some(Starts {
        times: keyframes.map(|sample| video.time(sample.start)).collect(),
        length: video.time(last.start + last.duration),
        sound: tracks
            .iter()
            .filter(|track| &track.kind == b"soun")
            .map(|track| track.name.clone())
            .collect(),
    })
}

/// Everything is checked on the way, because a damaged file can hold any
/// number. `None` means that something did not fit.
fn read(file: &[u8]) -> Option<Movie> {
    let tracks = tracks(child(file, b"moov")?)?;

    // Sound can begin before the video. Times cannot be negative, so move
    // everything by the longest such part.
    let shift = tracks.iter().map(|track| track.skip).max()?;
    let video = tracks.iter().find(|track| &track.kind == b"vide")?;
    let format = child(video.format, b"avc1")?;
    let number = |at: usize| Some(u16::from_be_bytes(format.get(at..at + 2)?.try_into().ok()?));
    let parameter_sets = parameter_sets(child(format.get(78..)?, b"avcC")?)?;
    let last = video.samples.last()?;

    Some(Movie {
        width: number(24)?,
        height: number(26)?,
        frame_duration: video.time(last.duration),
        parameter_sets,
        video: video.packets(file, shift, to_start_codes)?,
        sound: tracks
            .iter()
            .filter(|track| &track.kind == b"soun")
            .map(|track| {
                let packets = track.packets(file, shift, |data| Some(data.to_vec()))?;
                Some((track.name.clone(), packets))
            })
            .collect::<Option<_>>()?,
    })
}

fn tracks(index: &[u8]) -> Option<Vec<Track<'_>>> {
    boxes(index)
        .filter(|&(name, _)| name == b"trak")
        .map(|(_, content)| Track::read(content))
        .collect()
}

struct Track<'a> {
    kind: [u8; 4],
    name: String,
    timescale: u32,
    /// How much a player skips at the start.
    skip: Duration,
    /// The first entry of the format list.
    format: &'a [u8],
    samples: Vec<Sample>,
}

struct Sample {
    place: Range<usize>,
    start: u64,
    duration: u64,
    keyframe: bool,
}

impl<'a> Track<'a> {
    fn read(track: &'a [u8]) -> Option<Self> {
        let media = child(track, b"mdia")?;
        let timescale = number(child(media, b"mdhd")?, 12)?;
        if timescale == 0 {
            return None;
        }
        let handler = child(media, b"hdlr")?;
        let name = handler.get(24..)?.split(|&byte| byte == 0).next()?;
        let skip = match child(track, b"edts").and_then(|edits| child(edits, b"elst")) {
            Some(edit) if number(edit, 4)? == 1 => number(edit, 12)?,
            Some(_) => return None,
            None => 0,
        };
        let table = child(child(media, b"minf")?, b"stbl")?;
        Some(Self {
            kind: handler.get(8..12)?.try_into().ok()?,
            name: String::from_utf8_lossy(name).into_owned(),
            timescale,
            skip: to_time(skip.into(), timescale),
            format: child(table, b"stsd")?.get(8..)?,
            samples: samples(table)?,
        })
    }

    fn time(&self, ticks: u64) -> Duration {
        to_time(ticks, self.timescale)
    }

    fn packets(
        &self,
        file: &[u8],
        shift: Duration,
        convert: impl Fn(&[u8]) -> Option<Vec<u8>>,
    ) -> Option<Vec<Packet>> {
        self.samples
            .iter()
            .map(|sample| {
                Some(Packet {
                    data: convert(file.get(sample.place.clone())?)?.into(),
                    time: (shift + self.time(sample.start)).checked_sub(self.skip)?,
                    keyframe: sample.keyframe,
                })
            })
            .collect()
    }
}

/// Combines the lists of sizes, times and places.
fn samples(table: &[u8]) -> Option<Vec<Sample>> {
    let sizes = child(table, b"stsz")?;
    // A single size for all samples would be stored here.
    if number(sizes, 4)? != 0 {
        return None;
    }
    let sizes = numbers(sizes.get(8..)?, 1)?;
    let chunks = numbers(child(table, b"stco")?.get(4..)?, 1)?;
    let runs = numbers(child(table, b"stsc")?.get(4..)?, 3)?;
    let durations = numbers(child(table, b"stts")?.get(4..)?, 2)?;
    // Without this list, every sample is a keyframe.
    let keyframes = match child(table, b"stss") {
        Some(list) => Some(numbers(list.get(4..)?, 1)?),
        None => None,
    };

    let mut durations = durations
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|&[count, duration]| std::iter::repeat_n(u64::from(duration), count as usize));
    let mut sizes = sizes.iter().map(|&size| size as usize);
    let runs = runs.as_chunks::<3>().0;
    let mut run = 0;
    let mut samples = Vec::new();
    let mut start = 0;
    for (chunk, &offset) in (1..).zip(&chunks) {
        while runs.get(run + 1).is_some_and(|next| next[0] <= chunk) {
            run += 1;
        }
        let mut offset = offset as usize;
        for _ in 0..runs.get(run)?[1] {
            let size = sizes.next()?;
            let duration = durations.next()?;
            let number = samples.len() as u32 + 1;
            samples.push(Sample {
                place: offset..offset.checked_add(size)?,
                start,
                duration,
                keyframe: keyframes
                    .as_ref()
                    .is_none_or(|list| list.binary_search(&number).is_ok()),
            });
            offset += size;
            start += duration;
        }
    }
    (!samples.is_empty() && sizes.next().is_none()).then_some(samples)
}

/// The boxes inside `data`, as name and content.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let size = number(data, 0)? as usize;
        let name = data.get(4..8)?.try_into().ok()?;
        let content = data.get(8..size)?;
        data = &data[size..];
        Some((name, content))
    })
}

fn child<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data)
        .find(|(found, _)| *found == name)
        .map(|(_, content)| content)
}

fn number(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

/// A list that starts with its length, where each entry has `width` numbers.
fn numbers(data: &[u8], width: usize) -> Option<Vec<u32>> {
    let count = (number(data, 0)? as usize).checked_mul(width)?;
    let bytes = data.get(4..count.checked_mul(4)?.checked_add(4)?)?;
    let numbers = bytes.as_chunks::<4>().0.iter();
    Some(numbers.map(|&bytes| u32::from_be_bytes(bytes)).collect())
}

fn to_time(ticks: u64, timescale: u32) -> Duration {
    let nanos = u128::from(ticks) * 1_000_000_000 / u128::from(timescale);
    let time = Duration::from_nanos(nanos as u64);
    // Rounded down, so make sure that it turns into the same step again.
    if to_ticks(time, timescale) < ticks {
        time + Duration::from_nanos(1)
    } else {
        time
    }
}

/// The SPS and PPS, with start codes.
fn parameter_sets(config: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = config.get(5..)?;
    // One list for each kind. The first count shares its byte with other bits.
    for mask in [0x1f, 0xff] {
        let count = rest.first()? & mask;
        rest = &rest[1..];
        for _ in 0..count {
            let size = u16::from_be_bytes(rest.get(..2)?.try_into().ok()?) as usize;
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(rest.get(2..2 + size)?);
            rest = &rest[2 + size..];
        }
    }
    Some(out)
}

/// Swaps the length before each unit for a start code.
fn to_start_codes(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    while !data.is_empty() {
        let end = (number(data, 0)? as usize).checked_add(4)?;
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(data.get(4..end)?);
        data = &data[end..];
    }
    Some(out)
}
