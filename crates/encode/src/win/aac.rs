use std::{collections::VecDeque, time::Duration};

use lookback_buffer::Packet;
use windows::Win32::Media::MediaFoundation::*;

use super::{
    runtime::{Runtime, find_encoders},
    transform::{Transform, to_ticks},
};
use crate::{Error, Result};

const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
const BYTES_PER_FRAME: u32 = CHANNELS * 2;

/// 192 kbit/s, the best that Windows' encoder offers.
const BYTES_PER_SECOND: u32 = 24_000;

/// AAC packs 1024 frames at a time, each with a left and a right number.
pub const SAMPLES_PER_BLOCK: usize = 1024 * CHANNELS as usize;

/// Compresses 48000 Hz stereo sound with the AAC encoder in Windows.
pub struct AacEncoder {
    transform: Transform,
    /// When the blocks inside the encoder are heard, oldest first.
    times: VecDeque<Duration>,
    // Dropped last, because the transform needs it.
    _runtime: Runtime,
}

impl AacEncoder {
    /// The encoder puts this many frames of extra sound in front.
    pub const DELAY: u32 = 1024;

    pub fn new() -> Result<Self> {
        let runtime = Runtime::start()?;
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Audio,
            guidSubtype: MFAudioFormat_AAC,
        };
        let encoder = find_encoders(
            MFT_CATEGORY_AUDIO_ENCODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            output,
        )?
        .into_iter()
        .next()
        .ok_or(Error::NoAudioEncoder)?;

        // SAFETY: plain calls on valid objects.
        let transform = unsafe {
            let transform: IMFTransform = encoder.ActivateObject()?;
            let input = audio_format(&MFAudioFormat_PCM)?;
            input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, BYTES_PER_FRAME)?;
            input.SetUINT32(
                &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                SAMPLE_RATE * BYTES_PER_FRAME,
            )?;
            let output = audio_format(&MFAudioFormat_AAC)?;
            output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, BYTES_PER_SECOND)?;
            transform.SetInputType(0, &input, 0)?;
            transform.SetOutputType(0, &output, 0)?;
            transform
        };
        Ok(Self {
            transform: Transform::start(transform, false)?,
            times: VecDeque::new(),
            _runtime: runtime,
        })
    }

    /// Compresses one block that is heard at `time`. It must hold exactly
    /// [`SAMPLES_PER_BLOCK`] numbers. As with video, the packets that come out
    /// can belong to earlier blocks.
    pub fn encode(
        &mut self,
        time: Duration,
        samples: &[i16],
        packets: &mut Vec<Packet>,
    ) -> Result<()> {
        assert_eq!(samples.len(), SAMPLES_PER_BLOCK);
        let size = size_of_val(samples) as u32;
        // SAFETY: the buffer has room for `size` bytes and is only written
        // while locked. Any i16 can be read as bytes.
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(size)?;
            let mut start = std::ptr::null_mut();
            buffer.Lock(&mut start, None, None)?;
            start.copy_from_nonoverlapping(samples.as_ptr().cast(), size as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(size)?;

            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(to_ticks(time))?;
            sample.SetSampleDuration(to_ticks(Duration::from_secs(1024) / SAMPLE_RATE))?;
            sample
        };
        self.times.push_back(time);

        let first = packets.len();
        self.transform.push(&sample, packets)?;
        // One packet comes out for each block that went in. Use our own times,
        // because the encoder's own count goes wrong after a pause.
        for packet in &mut packets[first..] {
            packet.time = self.times.pop_front().ok_or(Error::Stuck)?;
            packet.keyframe = true;
        }
        Ok(())
    }
}

fn audio_format(kind: &windows::core::GUID) -> Result<IMFMediaType> {
    // SAFETY: plain calls on a valid object.
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        format.SetGUID(&MF_MT_SUBTYPE, kind)?;
        format.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
        format.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
        format.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        Ok(format)
    }
}
