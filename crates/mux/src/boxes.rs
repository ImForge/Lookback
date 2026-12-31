//! Builds the boxes of an MP4 file. The names and fields come from the
//! ISO 14496-12 (boxes) and 14496-15 (H.264 in MP4) standards. All numbers
//! are stored with the highest byte first.

use crate::{
    h264::ParameterSets,
    track::{Format, SAMPLE_RATE, Track},
};

pub const HEADER_SIZE: usize = 8;

/// "Do not rotate or scale", as a 3x3 matrix of fixed point numbers.
const IDENTITY_MATRIX: [u32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];

/// Lengths of the whole movie are in milliseconds.
const MOVIE_TIMESCALE: u32 = 1000;

/// Only used to size a player's buffers, so a rough number is fine.
const AUDIO_BITS_PER_SECOND: u32 = 192_000;

/// "Undetermined", as three 5 bit letters.
const LANGUAGE_UND: u16 = 0x55c4;

pub fn header(name: &[u8; 4], content_size: usize) -> [u8; HEADER_SIZE] {
    let mut out = [0; HEADER_SIZE];
    out[..4].copy_from_slice(&((content_size + HEADER_SIZE) as u32).to_be_bytes());
    out[4..].copy_from_slice(name);
    out
}

/// Collects the content of a box.
#[derive(Default)]
struct Content(Vec<u8>);

impl Content {
    /// Many boxes start with a version byte and three bytes of flags.
    fn versioned(flags: u32) -> Self {
        Self::default().u32(flags)
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self
    }

    fn zeros(mut self, count: usize) -> Self {
        self.0.resize(self.0.len() + count, 0);
        self
    }

    fn u16(self, value: u16) -> Self {
        self.bytes(&value.to_be_bytes())
    }

    fn u32(self, value: u32) -> Self {
        self.bytes(&value.to_be_bytes())
    }

    fn u32s(self, values: impl IntoIterator<Item = u32>) -> Self {
        values.into_iter().fold(self, Self::u32)
    }

    fn into_box(self, name: &[u8; 4]) -> Vec<u8> {
        [&header(name, self.0.len()), self.0.as_slice()].concat()
    }
}

fn parent(name: &[u8; 4], children: &[Vec<u8>]) -> Vec<u8> {
    Content(children.concat()).into_box(name)
}

pub fn file_type() -> Vec<u8> {
    Content::default()
        .bytes(b"isom")
        .u32(0x200)
        .bytes(b"isomiso2avc1mp41")
        .into_box(b"ftyp")
}

/// Describes all tracks. `start` is where in the file the first chunk is.
pub fn index(tracks: &[Track], start: u32) -> Vec<u8> {
    // The video decides how long the clip is.
    let duration = tracks
        .first()
        .map_or(0, |video| to_movie_time(video, video.duration()));
    let mut children = vec![movie_header(duration, tracks.len() as u32 + 1)];
    children.extend(
        (1..)
            .zip(tracks)
            .map(|(number, track)| track_box(track, number, duration, start)),
    );
    parent(b"moov", &children)
}

fn to_movie_time(track: &Track, ticks: u32) -> u32 {
    (u64::from(ticks) * u64::from(MOVIE_TIMESCALE) / u64::from(track.timescale)) as u32
}

fn track_box(track: &Track, number: u32, movie_duration: u32, start: u32) -> Vec<u8> {
    let left = track.duration().saturating_sub(track.skip);
    let duration = movie_duration.min(to_movie_time(track, left));
    let media_kind = match track.format {
        Format::Video { .. } => Content::versioned(1).zeros(8).into_box(b"vmhd"),
        Format::Audio { .. } => Content::versioned(0).zeros(4).into_box(b"smhd"),
    };
    parent(
        b"trak",
        &[
            track_header(track, number, duration),
            // Play `duration` of this track, starting after `skip`.
            parent(
                b"edts",
                &[Content::versioned(0)
                    .u32s([1, duration, track.skip, 0x1_0000])
                    .into_box(b"elst")],
            ),
            parent(
                b"mdia",
                &[
                    media_header(track),
                    handler(track),
                    parent(
                        b"minf",
                        &[media_kind, data_information(), sample_table(track, start)],
                    ),
                ],
            ),
        ],
    )
}

fn movie_header(duration: u32, next_track: u32) -> Vec<u8> {
    Content::versioned(0)
        .zeros(8) // created and modified: not set
        .u32(MOVIE_TIMESCALE)
        .u32(duration)
        .u32(0x1_0000) // normal speed
        .u16(0x100) // full volume
        .zeros(10)
        .u32s(IDENTITY_MATRIX)
        .zeros(24)
        .u32(next_track)
        .into_box(b"mvhd")
}

fn track_header(track: &Track, number: u32, duration: u32) -> Vec<u8> {
    // Sound tracks are alternatives to each other: only the first one is
    // switched on, and players let you pick another.
    let (enabled, group, volume, width, height) = match track.format {
        Format::Video { width, height, .. } => (true, 0, 0, width, height),
        Format::Audio { .. } => (number == 2, 1, 0x100, 0, 0),
    };
    Content::versioned(if enabled { 3 } else { 2 }) // 1: enabled, 2: in the movie
        .zeros(8)
        .u32(number)
        .zeros(4)
        .u32(duration)
        .zeros(10)
        .u16(group)
        .u16(volume)
        .zeros(2)
        .u32s(IDENTITY_MATRIX)
        .u32(u32::from(width) << 16)
        .u32(u32::from(height) << 16)
        .into_box(b"tkhd")
}

fn media_header(track: &Track) -> Vec<u8> {
    Content::versioned(0)
        .zeros(8)
        .u32(track.timescale)
        .u32(track.duration())
        .u16(LANGUAGE_UND)
        .zeros(2)
        .into_box(b"mdhd")
}

fn handler(track: &Track) -> Vec<u8> {
    let (kind, name) = match track.format {
        Format::Video { .. } => (b"vide", "Video"),
        Format::Audio { name } => (b"soun", name),
    };
    Content::versioned(0)
        .zeros(4)
        .bytes(kind)
        .zeros(12)
        .bytes(name.as_bytes())
        .zeros(1) // marks the end of the name
        .into_box(b"hdlr")
}

/// Says that the frames are in this same file.
fn data_information() -> Vec<u8> {
    let this_file = Content::versioned(1).into_box(b"url ");
    let references = Content::versioned(0).u32(1).bytes(&this_file);
    parent(b"dinf", &[references.into_box(b"dref")])
}

fn sample_table(track: &Track, start: u32) -> Vec<u8> {
    let samples = &track.samples;

    // Frame lengths, stored as (how many in a row, length).
    let mut durations: Vec<[u32; 2]> = Vec::new();
    for sample in samples {
        match durations.last_mut() {
            Some([run, duration]) if *duration == sample.duration => *run += 1,
            _ => durations.push([1, sample.duration]),
        }
    }

    // Chunk sizes, stored as (first chunk with this size, frames, format).
    // Chunk and frame numbers start at 1.
    let mut chunk_sizes: Vec<[u32; 3]> = Vec::new();
    for (number, chunk) in (1..).zip(&track.chunks) {
        let count = chunk.samples.len() as u32;
        if chunk_sizes.last().is_none_or(|last| last[1] != count) {
            chunk_sizes.push([number, count, 1]);
        }
    }

    let format = match &track.format {
        Format::Video {
            width,
            height,
            sets,
        } => video_format(*width, *height, sets),
        Format::Audio { .. } => audio_format(),
    };

    let mut children = vec![
        Content::versioned(0)
            .u32(1)
            .bytes(&format)
            .into_box(b"stsd"),
        Content::versioned(0)
            .u32(durations.len() as u32)
            .u32s(durations.into_iter().flatten())
            .into_box(b"stts"),
        Content::versioned(0)
            .u32(chunk_sizes.len() as u32)
            .u32s(chunk_sizes.into_iter().flatten())
            .into_box(b"stsc"),
        Content::versioned(0)
            .u32s([0, samples.len() as u32])
            .u32s(samples.iter().map(|sample| sample.data.len() as u32))
            .into_box(b"stsz"),
        Content::versioned(0)
            .u32(track.chunks.len() as u32)
            .u32s(track.chunks.iter().map(|chunk| start + chunk.offset))
            .into_box(b"stco"),
    ];
    // Without this list, every frame counts as a keyframe.
    if samples.iter().any(|sample| !sample.keyframe) {
        let keyframes: Vec<u32> = (1..)
            .zip(samples)
            .filter(|(_, sample)| sample.keyframe)
            .map(|(number, _)| number)
            .collect();
        children.push(
            Content::versioned(0)
                .u32(keyframes.len() as u32)
                .u32s(keyframes)
                .into_box(b"stss"),
        );
    }
    parent(b"stbl", &children)
}

fn video_format(width: u16, height: u16, sets: &ParameterSets) -> Vec<u8> {
    let decoder_config = Content::default()
        .bytes(&[1, sets.sps[1], sets.sps[2], sets.sps[3]]) // version, profile, level
        .bytes(&[0xff]) // unit lengths take 4 bytes
        .bytes(&[0xe1]) // one SPS
        .u16(sets.sps.len() as u16)
        .bytes(&sets.sps)
        .bytes(&[1]) // one PPS
        .u16(sets.pps.len() as u16)
        .bytes(&sets.pps)
        .into_box(b"avcC");

    // BT.709 colours in the "limited" 16 to 235 range, the HD video standard.
    let colour = Content::default()
        .bytes(b"nclx")
        .u16(1)
        .u16(1)
        .u16(1)
        .bytes(&[0])
        .into_box(b"colr");

    Content::default()
        .zeros(6)
        .u16(1) // which data reference to use
        .zeros(16)
        .u16(width)
        .u16(height)
        .u32(0x48_0000) // 72 dots per inch
        .u32(0x48_0000)
        .zeros(4)
        .u16(1) // one frame per sample
        .zeros(32)
        .u16(24) // colour depth
        .u16(0xffff)
        .bytes(&decoder_config)
        .bytes(&colour)
        .into_box(b"avc1")
}

fn audio_format() -> Vec<u8> {
    /// One field of the older MPEG-4 layout that sound settings still use.
    fn descriptor(tag: u8, content: Content) -> Vec<u8> {
        [&[tag, content.0.len() as u8], content.0.as_slice()].concat()
    }

    // 5 bits: AAC-LC (2). 4 bits: 48000 Hz (3). 4 bits: stereo (2).
    let decoder_setup = Content::default().u16(2 << 11 | 3 << 7 | 2 << 3);
    let decoder = Content::default()
        .bytes(&[0x40, 0x15]) // MPEG-4 sound
        .zeros(3)
        .u32s([AUDIO_BITS_PER_SECOND; 2])
        .bytes(&descriptor(5, decoder_setup));
    let stream = Content::default()
        .zeros(3)
        .bytes(&descriptor(4, decoder))
        .bytes(&descriptor(6, Content::default().bytes(&[2])));

    Content::default()
        .zeros(6)
        .u16(1) // which data reference to use
        .zeros(8)
        .u16(2) // channels
        .u16(16) // bits per number
        .zeros(4)
        .u32(SAMPLE_RATE << 16)
        .bytes(
            &Content::versioned(0)
                .bytes(&descriptor(3, stream))
                .into_box(b"esds"),
        )
        .into_box(b"mp4a")
}
