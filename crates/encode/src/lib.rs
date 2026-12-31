//! Compresses captured frames to H.264, and sound to AAC.
//!
//! The rest of the app only knows the [`VideoEncoder`] trait. The one
//! implementation today is [`MediaFoundation`], which is part of Windows. It
//! reaches the encoder chip of NVIDIA, AMD and Intel graphics cards through
//! one interface, and has a software encoder for machines without one.
#![cfg(windows)]

mod win;

use std::time::Duration;

use lookback_buffer::Packet;
use lookback_capture::GpuFrame;

pub use win::{AacEncoder, MediaFoundation, SAMPLES_PER_BLOCK, length, shrink};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this PC has no working H.264 encoder")]
    NoEncoder,

    #[error("Windows has no AAC encoder; Windows N needs the Media Feature Pack")]
    NoAudioEncoder,

    #[error("the encoder stopped responding")]
    Stuck,

    #[error("the clip is too long for a file this small; cut it first, or choose a larger size")]
    TooLong,

    #[error("stopped")]
    Cancelled,

    #[error(transparent)]
    Capture(#[from] lookback_capture::Error),

    #[error("Windows reported an error: {0}")]
    Windows(#[from] windows::core::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy)]
pub struct VideoSettings {
    /// Size of the video. Both numbers must be even, because H.264 stores
    /// colour at half size.
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bits_per_second: u32,
}

/// Turns frames into packets, with a keyframe every second and packets in the
/// order they are shown.
pub trait VideoEncoder {
    /// For the log, so bug reports say which encoder was used.
    fn name(&self) -> &str;

    /// Hands over one frame. Its shape may differ from the video's, in which
    /// case it is scaled to fit and centred on black.
    ///
    /// Encoders work on several frames at once, so the packets added to
    /// `packets` usually belong to earlier frames. Returns false if the encoder was too
    /// busy and the frame was skipped.
    fn encode(
        &mut self,
        frame: &GpuFrame,
        time: Duration,
        packets: &mut Vec<Packet>,
    ) -> Result<bool>;

    /// Finishes the frames that are still being worked on.
    fn finish(&mut self, packets: &mut Vec<Packet>) -> Result<()>;

    /// The SPS and PPS that describe the video, or nothing if the encoder only
    /// puts them inside keyframes. Known once the first packet is out.
    fn parameter_sets(&self) -> Vec<u8>;
}
