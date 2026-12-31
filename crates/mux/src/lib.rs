//! Writes H.264 video into an MP4 file.
//!
//! An MP4 is a tree of "boxes". Each box is a 4 byte size, a 4 letter name
//! and its content, which can be more boxes. A clip has three at the top:
//!
//! * `ftyp`: says that this is an MP4.
//! * `moov`: the index, with the picture size, when each frame is shown, and
//!   where its bytes are.
//! * `mdat`: the compressed frames themselves.
//!
//! The frames are copied as they are. Nothing is encoded again, which is why
//! saving a clip is almost free.

mod boxes;
mod h264;

use std::{io::Write, time::Duration};

use lookback_buffer::Packet;

use h264::ParameterSets;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("there is no video to save yet")]
    Empty,

    #[error("the clip does not start on a keyframe")]
    NoKeyframe,

    #[error("the encoder did not describe its video (no SPS and PPS)")]
    NoParameterSets,

    #[error("clips over 4 GB are not supported")]
    TooLarge,

    #[error("could not write the clip: {0}")]
    Io(#[from] std::io::Error),
}

/// What a player must know about the video before it can decode it.
#[derive(Debug, Clone, Copy)]
pub struct VideoInfo<'a> {
    pub width: u16,
    pub height: u16,
    /// How long the last frame stays on screen.
    pub frame_duration: Duration,
    /// The encoder's description of the video, for encoders that do not
    /// repeat it inside each keyframe. May be empty.
    pub parameter_sets: &'a [u8],
}

/// A frame as it is stored in the file.
struct Sample {
    data: Vec<u8>,
    /// In units of `1 / TIMESCALE` seconds.
    duration: u32,
    keyframe: bool,
}

/// MP4 stores times as whole numbers of this fraction of a second. 90000 is
/// the usual choice for video, because common frame rates divide it evenly.
const TIMESCALE: u32 = 90_000;

pub fn write_mp4(out: &mut impl Write, info: VideoInfo, packets: &[Packet]) -> Result<(), Error> {
    let first = packets.first().ok_or(Error::Empty)?;
    if !first.keyframe {
        return Err(Error::NoKeyframe);
    }
    let sets = ParameterSets::find(&first.data)
        .or_else(|| ParameterSets::find(info.parameter_sets))
        .ok_or(Error::NoParameterSets)?;

    let samples = to_samples(packets, info.frame_duration);
    let video_bytes: usize = samples.iter().map(|sample| sample.data.len()).sum();
    // Keep some room for the index, which is far smaller than this.
    if video_bytes > (u32::MAX - (1 << 28)) as usize {
        return Err(Error::TooLarge);
    }

    // The index holds the position of the frames, which come after the index.
    // Its size does not depend on that position, so build it once to measure.
    let file_type = boxes::file_type();
    let index_size = boxes::index(info, &sets, &samples, 0).len();
    let video_start = file_type.len() + index_size + boxes::HEADER_SIZE;
    let index = boxes::index(info, &sets, &samples, video_start as u32);

    out.write_all(&file_type)?;
    out.write_all(&index)?;
    out.write_all(&boxes::header(b"mdat", video_bytes))?;
    for sample in &samples {
        out.write_all(&sample.data)?;
    }
    Ok(())
}

fn to_samples(packets: &[Packet], last_duration: Duration) -> Vec<Sample> {
    // Convert each moment, not each length, so rounding never adds up.
    let start = packets[0].time;
    let ticks = |time: Duration| {
        let nanos = time.saturating_sub(start).as_nanos() * u128::from(TIMESCALE);
        ((nanos + 500_000_000) / 1_000_000_000) as u64
    };
    packets
        .iter()
        .enumerate()
        .map(|(i, packet)| {
            let end = match packets.get(i + 1) {
                Some(next) => next.time,
                None => packet.time + last_duration,
            };
            Sample {
                data: h264::to_length_prefixed(&packet.data),
                duration: (ticks(end) - ticks(packet.time)) as u32,
                keyframe: packet.keyframe,
            }
        })
        .collect()
}
