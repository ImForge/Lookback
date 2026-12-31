//! Writes H.264 video and AAC sound into an MP4 file, and reads it back.
//!
//! An MP4 is a tree of "boxes". Each box is a 4 byte size, a 4 letter name
//! and its content, which can be more boxes. A clip has three at the top:
//!
//! * `ftyp`: says that this is an MP4.
//! * `moov`: the index, which lists for each *track* (the video, and every sound
//!   source) when each frame is shown and where its bytes are.
//! * `mdat`: the compressed frames themselves, with a second of video, then the
//!   same second of sound, and so on. That way a player reads the file from
//!   front to back without jumping around.
//!
//! The frames are copied as they are. Nothing is encoded again, which is why
//! saving a clip is almost free.

mod boxes;
mod h264;
mod read;
mod session;
mod track;

use std::{io::Write, time::Duration};

use lookback_buffer::Packet;

pub use read::{Movie, Starts};
pub use session::{SessionFormat, SessionWriter, recover};

use h264::ParameterSets;
use track::Track;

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

    #[error("this video is damaged, or not laid out like the clips that Lookback records")]
    Unknown,

    #[error("could not write the clip: {0}")]
    Io(#[from] std::io::Error),
}

/// The picture track. The first packet must be a keyframe.
#[derive(Debug, Clone, Copy)]
pub struct Video<'a> {
    pub packets: &'a [Packet],
    pub width: u16,
    pub height: u16,
    /// How long the last frame stays on screen.
    pub frame_duration: Duration,
    /// The encoder's description of the video, for encoders that do not
    /// repeat it inside each keyframe. May be empty.
    pub parameter_sets: &'a [u8],
}

/// A sound track: AAC-LC in stereo at 48000 Hz.
#[derive(Debug, Clone, Copy)]
pub struct Audio<'a> {
    /// Uses the same clock as the video, and should start no later than it.
    pub packets: &'a [Packet],
    /// Shown by players that let you pick a track.
    pub name: &'a str,
}

/// Writes a clip that starts with the first video packet. Sound from before
/// that moment is skipped by the player. Tracks without packets are left out.
pub fn write_mp4(out: &mut impl Write, video: Video, audio: &[Audio]) -> Result<(), Error> {
    let first = video.packets.first().ok_or(Error::Empty)?;
    if !first.keyframe {
        return Err(Error::NoKeyframe);
    }
    let sets = ParameterSets::find(&first.data)
        .or_else(|| ParameterSets::find(video.parameter_sets))
        .ok_or(Error::NoParameterSets)?;

    let mut tracks = vec![Track::video(video, sets)];
    tracks.extend(
        audio
            .iter()
            .filter(|audio| !audio.packets.is_empty())
            .map(|audio| Track::audio(audio, first.time)),
    );

    let total: usize = tracks.iter().map(Track::bytes).sum();
    // Keep some room for the index, which is far smaller than this.
    if total > (u32::MAX - (1 << 28)) as usize {
        return Err(Error::TooLarge);
    }

    let order = track::lay_out(&mut tracks);
    // The index holds the position of the frames, which come after the index.
    // Its size does not depend on that position, so build it once to measure.
    let file_type = boxes::file_type();
    let index_size = boxes::index(&tracks, 0).len();
    let start = file_type.len() + index_size + boxes::HEADER_SIZE;

    out.write_all(&file_type)?;
    out.write_all(&boxes::index(&tracks, start as u64))?;
    out.write_all(&boxes::header(b"mdat", total))?;
    for (track, chunk) in order {
        for data in &tracks[track].data[tracks[track].chunks[chunk].samples.clone()] {
            out.write_all(data)?;
        }
    }
    Ok(())
}
