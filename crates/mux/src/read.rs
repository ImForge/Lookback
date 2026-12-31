//! Reads back the MP4 files that this crate writes, to cut or join them
//! without encoding anything again. Files from other programs can be laid out
//! in ways that this does not know, and give [`Error::Unknown`].

use std::{
    io::{BufReader, Read, Seek, SeekFrom},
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
    /// Reads the part from `start` to `end`, counted from the start of the
    /// clip. A clip must begin on a keyframe, so it can begin up to a second
    /// earlier.
    pub fn read(file: impl Read + Seek, start: Duration, end: Duration) -> Result<Self, Error> {
        let mut file = BufReader::new(file);
        let index = find_index(&mut file)?;
        let bytes = file.seek(SeekFrom::End(0))?;
        file.rewind()?;
        let about = About::read(&index).ok_or(Error::Unknown)?;
        let tracks = &about.tracks;
        // Sound can begin before the video. Times cannot be negative, so move
        // everything by the longest such part.
        let shift = tracks.iter().map(|track| track.skip).max();
        let shift = shift.unwrap_or_default();

        let video = &tracks[about.video];
        let samples = &video.samples;
        let first = samples
            .iter()
            .rposition(|sample| sample.keyframe && video.time(sample.start) <= start)
            .unwrap_or(0);
        let last = samples.partition_point(|sample| video.time(sample.start) < end);
        // One frame always stays, so that there is a clip.
        let samples = &samples[first..last.max(first + 1)];
        let from = video.time(samples[0].start);
        let frame_duration = video.time(samples[samples.len() - 1].duration);
        let packets = video.packets(&mut file, bytes, shift, samples)?;
        let packets = packets.into_iter().map(|packet| {
            Some(Packet {
                data: to_start_codes(&packet.data)?.into(),
                ..packet
            })
        });
        let packets = packets.collect::<Option<_>>().ok_or(Error::Unknown)?;

        let mut sound = Vec::new();
        for track in tracks.iter().filter(|track| &track.kind == b"soun") {
            let time = |sample: &Sample| track.time(sample.start);
            // The block that plays at the start began before it.
            let first = track
                .samples
                .iter()
                .rposition(|sample| time(sample) <= from + track.skip)
                .unwrap_or(0);
            let last = track
                .samples
                .partition_point(|sample| time(sample) < end.saturating_add(track.skip));
            let samples = track.samples.get(first..last).unwrap_or_default();
            let packets = track.packets(&mut file, bytes, shift, samples)?;
            sound.push((track.name.clone(), packets));
        }
        Ok(Self {
            video: packets,
            width: about.width,
            height: about.height,
            frame_duration,
            parameter_sets: about.parameter_sets,
            sound,
        })
    }

    pub fn length(&self) -> Duration {
        match (self.video.first(), self.video.last()) {
            (Some(first), Some(last)) => last.time - first.time + self.frame_duration,
            _ => Duration::ZERO,
        }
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
    pub fn read(file: impl Read + Seek) -> Result<Self, Error> {
        let index = find_index(&mut BufReader::new(file))?;
        let about = About::read(&index).ok_or(Error::Unknown)?;
        let video = &about.tracks[about.video];
        let keyframes = video.samples.iter().filter(|sample| sample.keyframe);
        let sound = about.tracks.iter().filter(|track| &track.kind == b"soun");
        Ok(Self {
            times: keyframes.map(|sample| video.time(sample.start)).collect(),
            length: video.length(),
            sound: sound.map(|track| track.name.clone()).collect(),
        })
    }
}

/// Goes from box to box until the index, which can be at either end.
fn find_index(file: &mut (impl Read + Seek)) -> Result<Vec<u8>, Error> {
    loop {
        let (name, size) = next_box(file)?;
        if &name == b"moov" {
            let mut index = Vec::new();
            file.take(size).read_to_end(&mut index)?;
            return Ok(index);
        }
        let size = i64::try_from(size).map_err(|_| Error::Unknown)?;
        file.seek(SeekFrom::Current(size))?;
    }
}

/// Reads the start of a box. Returns its name and the size of its content.
pub fn next_box(file: &mut impl Read) -> Result<([u8; 4], u64), Error> {
    let mut read = || {
        let mut bytes = [0; 4];
        file.read_exact(&mut bytes).map(|()| bytes)
    };
    let (size, name) = (u32::from_be_bytes(read()?), read()?);
    let (size, header) = match size {
        // The real size follows.
        1 => {
            let (high, low) = (u32::from_be_bytes(read()?), u32::from_be_bytes(read()?));
            (u64::from(high) << 32 | u64::from(low), 16)
        }
        size => (size.into(), 8),
    };
    Ok((name, size.checked_sub(header).ok_or(Error::Unknown)?))
}

/// An index that has at least one frame of video in it, unless it is the empty
/// one at the start of a recording.
pub struct About {
    pub width: u16,
    pub height: u16,
    pub parameter_sets: Vec<u8>,
    pub tracks: Vec<Track>,
    /// Which of `tracks` is the video.
    video: usize,
}

impl About {
    fn read(index: &[u8]) -> Option<Self> {
        let about = Self::read_empty(index)?;
        (!about.tracks[about.video].samples.is_empty()).then_some(about)
    }

    /// Everything is checked on the way, because a damaged file can hold any
    /// number. `None` means that something did not fit.
    pub fn read_empty(index: &[u8]) -> Option<Self> {
        let mut tracks = Vec::new();
        let mut picture = None;
        for (_, content) in boxes(index).filter(|&(name, _)| name == b"trak") {
            let (track, format) = Track::read(content)?;
            if &track.kind == b"vide" && picture.is_none() {
                let format = child(format, b"avc1")?;
                let number = |at: usize| {
                    let bytes = format.get(at..at + 2)?;
                    Some(u16::from_be_bytes(bytes.try_into().ok()?))
                };
                let sets = parameter_sets(child(format.get(78..)?, b"avcC")?)?;
                picture = Some((tracks.len(), number(24)?, number(26)?, sets));
            }
            tracks.push(track);
        }
        let (video, width, height, parameter_sets) = picture?;
        Some(Self {
            width,
            height,
            parameter_sets,
            tracks,
            video,
        })
    }
}

pub struct Track {
    pub kind: [u8; 4],
    pub name: String,
    timescale: u32,
    /// How much a player skips at the start.
    pub skip: Duration,
    samples: Vec<Sample>,
}

struct Sample {
    place: Range<u64>,
    start: u64,
    duration: u64,
    keyframe: bool,
}

impl Track {
    /// The track, and the list of its formats.
    fn read(track: &[u8]) -> Option<(Self, &[u8])> {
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
        let track = Self {
            kind: handler.get(8..12)?.try_into().ok()?,
            name: String::from_utf8_lossy(name).into_owned(),
            timescale,
            skip: to_time(skip.into(), timescale),
            samples: samples(table)?,
        };
        Some((track, child(table, b"stsd")?.get(8..)?))
    }

    fn length(&self) -> Duration {
        let last = self.samples.last();
        self.time(last.map_or(0, |last| last.start + last.duration))
    }

    fn time(&self, ticks: u64) -> Duration {
        to_time(ticks, self.timescale)
    }

    /// Reads the bytes of some samples of this track, from a file that is
    /// `bytes` long.
    fn packets(
        &self,
        file: &mut (impl Read + Seek),
        bytes: u64,
        shift: Duration,
        samples: &[Sample],
    ) -> Result<Vec<Packet>, Error> {
        let mut packets = Vec::with_capacity(samples.len());
        let mut position = file.stream_position()?;
        for sample in samples {
            if sample.place.end > bytes {
                return Err(Error::Unknown);
            }
            if sample.place.start != position {
                file.seek(SeekFrom::Start(sample.place.start))?;
            }
            let mut data = vec![0; (sample.place.end - sample.place.start) as usize];
            file.read_exact(&mut data)?;
            position = sample.place.end;
            packets.push(Packet {
                data: data.into(),
                time: (shift + self.time(sample.start))
                    .checked_sub(self.skip)
                    .ok_or(Error::Unknown)?,
                keyframe: sample.keyframe,
            });
        }
        Ok(packets)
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
    let chunks: Vec<u64> = match child(table, b"stco") {
        Some(list) => {
            let places = numbers(list.get(4..)?, 1)?;
            places.into_iter().map(u64::from).collect()
        }
        // The same with larger numbers.
        None => numbers(child(table, b"co64")?.get(4..)?, 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[high, low]| u64::from(high) << 32 | u64::from(low))
            .collect(),
    };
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
    let mut sizes = sizes.iter().map(|&size| u64::from(size));
    let runs = runs.as_chunks::<3>().0;
    let mut run = 0;
    let mut samples = Vec::new();
    let mut start = 0;
    for (chunk, &offset) in (1..).zip(&chunks) {
        while runs.get(run + 1).is_some_and(|next| next[0] <= chunk) {
            run += 1;
        }
        let mut offset = offset;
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
    sizes.next().is_none().then_some(samples)
}

/// The boxes inside `data`, as name and content.
pub fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let size = number(data, 0)? as usize;
        let name = data.get(4..8)?.try_into().ok()?;
        let content = data.get(8..size)?;
        data = &data[size..];
        Some((name, content))
    })
}

pub fn child<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data)
        .find(|(found, _)| *found == name)
        .map(|(_, content)| content)
}

pub fn number(data: &[u8], at: usize) -> Option<u32> {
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
