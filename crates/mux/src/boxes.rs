//! Builds the boxes of an MP4 file. The names and fields come from the
//! ISO 14496-12 (boxes) and 14496-15 (H.264 in MP4) standards. All numbers
//! are stored with the highest byte first.

use super::{Sample, TIMESCALE, VideoInfo, h264::ParameterSets};

pub const HEADER_SIZE: usize = 8;

/// "Do not rotate or scale", as a 3x3 matrix of fixed point numbers.
const IDENTITY_MATRIX: [u32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];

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

pub fn index(info: VideoInfo, sets: &ParameterSets, samples: &[Sample], start: u32) -> Vec<u8> {
    let duration = samples.iter().map(|sample| sample.duration).sum();
    parent(
        b"moov",
        &[
            movie_header(duration),
            parent(
                b"trak",
                &[
                    track_header(info, duration),
                    parent(
                        b"mdia",
                        &[
                            media_header(duration),
                            handler(),
                            parent(
                                b"minf",
                                &[
                                    Content::versioned(1).zeros(8).into_box(b"vmhd"),
                                    data_information(),
                                    sample_table(info, sets, samples, start),
                                ],
                            ),
                        ],
                    ),
                ],
            ),
        ],
    )
}

fn movie_header(duration: u32) -> Vec<u8> {
    Content::versioned(0)
        .zeros(8) // created and modified: not set
        .u32(TIMESCALE)
        .u32(duration)
        .u32(0x1_0000) // normal speed
        .u16(0x100) // full volume
        .zeros(10)
        .u32s(IDENTITY_MATRIX)
        .zeros(24)
        .u32(2) // the next free track number
        .into_box(b"mvhd")
}

fn track_header(info: VideoInfo, duration: u32) -> Vec<u8> {
    Content::versioned(3) // enabled, and part of the movie
        .zeros(8)
        .u32(1) // track number
        .zeros(4)
        .u32(duration)
        .zeros(16)
        .u32s(IDENTITY_MATRIX)
        .u32(u32::from(info.width) << 16)
        .u32(u32::from(info.height) << 16)
        .into_box(b"tkhd")
}

fn media_header(duration: u32) -> Vec<u8> {
    Content::versioned(0)
        .zeros(8)
        .u32(TIMESCALE)
        .u32(duration)
        .u16(LANGUAGE_UND)
        .zeros(2)
        .into_box(b"mdhd")
}

fn handler() -> Vec<u8> {
    Content::versioned(0)
        .zeros(4)
        .bytes(b"vide")
        .zeros(12)
        .bytes(b"Video\0")
        .into_box(b"hdlr")
}

/// Says that the frames are in this same file.
fn data_information() -> Vec<u8> {
    let this_file = Content::versioned(1).into_box(b"url ");
    let references = Content::versioned(0).u32(1).bytes(&this_file);
    parent(b"dinf", &[references.into_box(b"dref")])
}

fn sample_table(info: VideoInfo, sets: &ParameterSets, samples: &[Sample], start: u32) -> Vec<u8> {
    let count = samples.len() as u32;

    // Frame lengths, stored as (how many in a row, length).
    let mut durations: Vec<[u32; 2]> = Vec::new();
    for sample in samples {
        match durations.last_mut() {
            Some([run, duration]) if *duration == sample.duration => *run += 1,
            _ => durations.push([1, sample.duration]),
        }
    }

    // Frame numbers start at 1.
    let keyframes: Vec<u32> = (1..)
        .zip(samples)
        .filter(|(_, sample)| sample.keyframe)
        .map(|(number, _)| number)
        .collect();

    let sizes = samples.iter().map(|sample| sample.data.len() as u32);

    parent(
        b"stbl",
        &[
            Content::versioned(0)
                .u32(1)
                .bytes(&video_format(info, sets))
                .into_box(b"stsd"),
            Content::versioned(0)
                .u32(durations.len() as u32)
                .u32s(durations.into_iter().flatten())
                .into_box(b"stts"),
            Content::versioned(0)
                .u32(keyframes.len() as u32)
                .u32s(keyframes)
                .into_box(b"stss"),
            // All frames follow each other, so they form a single chunk.
            Content::versioned(0)
                .u32s([1, 1, count, 1])
                .into_box(b"stsc"),
            Content::versioned(0)
                .u32s([0, count])
                .u32s(sizes)
                .into_box(b"stsz"),
            Content::versioned(0).u32s([1, start]).into_box(b"stco"),
        ],
    )
}

fn video_format(info: VideoInfo, sets: &ParameterSets) -> Vec<u8> {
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
        .u16(info.width)
        .u16(info.height)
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
