//! Makes a smaller copy of a clip, for apps that refuse large files.

use std::{fs, path::Path, time::Duration};

use windows::{
    Win32::Media::MediaFoundation::*,
    core::{GUID, HSTRING},
};

use super::runtime::Runtime;
use crate::{Error, Result};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u32 = 2;
/// Media Foundation counts time in steps of 100 ns.
const TICKS_PER_SECOND: u64 = 10_000_000;

/// What to aim for, as a part of the size that is allowed. Encoders do not hit
/// their target exactly.
const FIRST_AIM: f64 = 0.92;
/// How often to try, with a lower aim each time.
const ATTEMPTS: usize = 4;

/// Below this, there is nothing left to recognise.
const LEAST_BITS_PER_SECOND: f64 = 200_000.0;

/// Writes a copy of `source` to `destination` that takes at most `max_bytes`.
///
/// The sound tracks with the numbers in `sound`, counted from zero, are mixed
/// into one, because most apps only play the first. `progress` is told which
/// part is done, from 0 to 1, and stops everything by returning false.
pub fn shrink(
    source: &Path,
    sound: &[usize],
    destination: &Path,
    max_bytes: u64,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<()> {
    let _runtime = Runtime::start()?;
    // SAFETY: Media Foundation runs until the end of this function.
    let (about, sound) = unsafe { (About::read(source)?, mixed_sound(source, sound)?) };
    // Encoder chips are fast, but not every one works with every size.
    let mut hardware = true;
    let mut attempts = 1;
    let mut part = FIRST_AIM;
    loop {
        let plan = Plan::new(&about, max_bytes as f64 * part, !sound.is_empty())?;
        tracing::info!(?plan, hardware, "making a smaller copy");
        // SAFETY: as above.
        let written = unsafe { write(source, &sound, destination, &plan, hardware, progress) };
        match written {
            Ok(()) => {}
            Err(Error::Windows(error)) if hardware => {
                tracing::warn!(%error, "trying again without the graphics card");
                hardware = false;
                continue;
            }
            Err(error) => return Err(error),
        }
        let bytes = fs::metadata(destination).map_or(u64::MAX, |file| file.len());
        if bytes <= max_bytes {
            return Ok(());
        }
        tracing::info!(bytes, max_bytes, "still too large");
        if attempts == ATTEMPTS {
            return Err(Error::TooLong);
        }
        attempts += 1;
        // Some encoders miss by the same factor every time.
        part *= (max_bytes as f64 / bytes as f64 * 0.95).min(0.85);
    }
}

/// The clip as it is.
struct About {
    width: u32,
    height: u32,
    fps: f64,
    seconds: f64,
}

impl About {
    /// # Safety
    ///
    /// Media Foundation must be running, as for everything below.
    unsafe fn read(source: &Path) -> Result<Self> {
        // SAFETY: plain calls on valid objects.
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(source), None)?;
            let format = reader.GetNativeMediaType(VIDEO, 0)?;
            let (width, height) = halves(format.GetUINT64(&MF_MT_FRAME_SIZE)?);
            let (frames, per) = halves(format.GetUINT64(&MF_MT_FRAME_RATE)?);
            let length = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            let length = u64::try_from(&length)?;
            Ok(Self {
                width,
                height,
                fps: f64::from(frames) / f64::from(per.max(1)),
                seconds: (length as f64 / TICKS_PER_SECOND as f64).max(0.1),
            })
        }
    }
}

/// How to make the copy.
#[derive(Debug, PartialEq)]
struct Plan {
    width: u32,
    height: u32,
    fps: u32,
    video_bits_per_second: u32,
    /// Windows' AAC encoder only knows a few of these.
    sound_bytes_per_second: u32,
    /// The length of the clip in ticks.
    length: u64,
}

impl Plan {
    fn new(about: &About, bytes: f64, with_sound: bool) -> Result<Self> {
        let total = bytes * 8.0 / about.seconds;
        let sound_bytes_per_second = match (with_sound, total) {
            (false, _) => 0,
            (true, ..1_000_000.0) => 12_000,
            (true, _) => 16_000,
        };
        let video = total - f64::from(sound_bytes_per_second) * 8.0;
        if video < LEAST_BITS_PER_SECOND {
            return Err(Error::TooLong);
        }
        // With few bits, a smaller picture looks better than a blocky one.
        let (max_height, max_fps) = match video {
            ..500_000.0 => (360, 30),
            ..1_200_000.0 => (480, 30),
            ..2_500_000.0 => (720, 30),
            ..6_000_000.0 => (720, 60),
            _ => (1080, 60),
        };
        let height = about.height.min(max_height);
        let width = u64::from(about.width) * u64::from(height) / u64::from(about.height.max(1));
        Ok(Self {
            width: (width as u32).max(64) & !1,
            height: height.max(64) & !1,
            fps: (about.fps.round() as u32).clamp(1, max_fps),
            video_bits_per_second: video.min(20_000_000.0) as u32,
            sound_bytes_per_second,
            length: (about.seconds * TICKS_PER_SECOND as f64) as u64,
        })
    }
}

/// # Safety
///
/// Media Foundation must be running.
unsafe fn write(
    source: &Path,
    sound: &[i16],
    destination: &Path,
    plan: &Plan,
    hardware: bool,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<()> {
    // SAFETY: plain calls on valid objects.
    unsafe {
        let options = attributes()?;
        options.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(source), &options)?;
        only_stream(&reader, VIDEO)?;
        let picture = picture_format(plan, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(VIDEO, None, &picture)?;

        let options = attributes()?;
        options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, hardware.into())?;
        // The file has another ending until it is complete.
        options.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(destination), None, &options)?;
        let output = picture_format(plan, &MFVideoFormat_H264)?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, plan.video_bits_per_second)?;
        output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let video = writer.AddStream(&output)?;
        // Some encoders take the number above as a mere hint, unless they are
        // asked for a constant rate.
        let rate = attributes()?;
        let constant = eAVEncCommonRateControlMode_CBR.0 as u32;
        rate.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, constant)?;
        rate.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, plan.video_bits_per_second)?;
        writer
            .SetInputMediaType(video, &picture, &rate)
            .or_else(|_| writer.SetInputMediaType(video, &picture, None))?;
        let audio = if sound.is_empty() {
            None
        } else {
            let output = sound_format(&MFAudioFormat_AAC)?;
            output.SetUINT32(
                &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                plan.sound_bytes_per_second,
            )?;
            let audio = writer.AddStream(&output)?;
            writer.SetInputMediaType(audio, &sound_format(&MFAudioFormat_PCM)?, None)?;
            Some(audio)
        };
        writer.BeginWriting()?;

        let mut sound = sound
            .chunks((SAMPLE_RATE * CHANNELS) as usize)
            .zip(0_u64..)
            .peekable();
        let mut frame = 0;
        while let Some((sample, time)) = next_sample(&reader, VIDEO)? {
            // Leave out frames if there are too many for the wanted rate.
            let due = frame * TICKS_PER_SECOND / u64::from(plan.fps);
            let tolerance = TICKS_PER_SECOND / u64::from(plan.fps) / 4;
            if time + tolerance < due {
                continue;
            }
            frame = (time + tolerance) * u64::from(plan.fps) / TICKS_PER_SECOND + 1;
            sample.SetSampleTime(time as i64)?;
            sample.SetSampleDuration((TICKS_PER_SECOND / u64::from(plan.fps)) as i64)?;
            // Sound goes in a second ahead, so the writer can always go on.
            if let Some(audio) = audio {
                let starts_by_now = |(_, second): &(_, u64)| second * TICKS_PER_SECOND <= time;
                while let Some((samples, second)) = sound.next_if(starts_by_now) {
                    write_sound(&writer, audio, samples, second)?;
                }
            }
            writer.WriteSample(video, &sample)?;
            if !progress((time as f32 / plan.length as f32).min(1.0)) {
                return Err(Error::Cancelled);
            }
        }
        if let Some(audio) = audio {
            for (samples, second) in sound {
                write_sound(&writer, audio, samples, second)?;
            }
        }
        writer.Finalize()?;
        Ok(())
    }
}

/// # Safety
///
/// Media Foundation must be running.
unsafe fn write_sound(
    writer: &IMFSinkWriter,
    stream: u32,
    samples: &[i16],
    second: u64,
) -> Result<()> {
    let bytes = size_of_val(samples);
    // SAFETY: the new buffer has room for exactly these bytes.
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes as u32)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&mut data, None, None)?;
        std::ptr::copy_nonoverlapping(samples.as_ptr().cast(), data, bytes);
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime((second * TICKS_PER_SECOND) as i64)?;
        let length = samples.len() as u64 * TICKS_PER_SECOND / u64::from(SAMPLE_RATE * CHANNELS);
        sample.SetSampleDuration(length as i64)?;
        Ok(writer.WriteSample(stream, &sample)?)
    }
}

/// Reads these sound tracks and adds them up.
///
/// # Safety
///
/// Media Foundation must be running.
unsafe fn mixed_sound(source: &Path, tracks: &[usize]) -> Result<Vec<i16>> {
    let mut mixed: Vec<i16> = Vec::new();
    // SAFETY: buffers are only read while they are locked, and within their
    // length. They hold 16 bit numbers, because that format was asked for.
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(source), None)?;
        let mut streams = Vec::new();
        for stream in 0.. {
            let Ok(format) = reader.GetNativeMediaType(stream, 0) else {
                break;
            };
            if format.GetGUID(&MF_MT_MAJOR_TYPE)? == MFMediaType_Audio {
                streams.push(stream);
            }
        }
        for &stream in tracks.iter().filter_map(|&track| streams.get(track)) {
            // Each track is read from the start with a reader of its own.
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(source), None)?;
            only_stream(&reader, stream)?;
            reader.SetCurrentMediaType(stream, None, &sound_format(&MFAudioFormat_PCM)?)?;
            while let Some((sample, time)) = next_sample(&reader, stream)? {
                let frame = time * u64::from(SAMPLE_RATE) / TICKS_PER_SECOND;
                let from = frame as usize * CHANNELS as usize;
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                let samples = std::slice::from_raw_parts(data.cast::<i16>(), length as usize / 2);
                add(&mut mixed, from, samples);
                buffer.Unlock()?;
            }
        }
    }
    Ok(mixed)
}

/// Adds `samples` to what is there already, starting at `from`.
fn add(mixed: &mut Vec<i16>, from: usize, samples: &[i16]) {
    let end = from + samples.len();
    if mixed.len() < end {
        mixed.resize(end, 0);
    }
    for (sum, sample) in mixed[from..end].iter_mut().zip(samples) {
        *sum = sum.saturating_add(*sample);
    }
}

/// The next piece of a stream and its time, or `None` at the end.
///
/// # Safety
///
/// Media Foundation must be running.
unsafe fn next_sample(reader: &IMFSourceReader, stream: u32) -> Result<Option<(IMFSample, u64)>> {
    loop {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        // SAFETY: Windows fills in the three values.
        unsafe {
            reader.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
        }
        if let Some(sample) = sample {
            return Ok(Some((sample, time.max(0) as u64)));
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}

/// # Safety
///
/// Media Foundation must be running.
unsafe fn only_stream(reader: &IMFSourceReader, stream: u32) -> Result<()> {
    // SAFETY: plain calls on a valid object.
    unsafe {
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        Ok(reader.SetStreamSelection(stream, true)?)
    }
}

/// # Safety
///
/// Media Foundation must be running.
unsafe fn picture_format(plan: &Plan, kind: &GUID) -> Result<IMFMediaType> {
    // SAFETY: plain calls on a valid object.
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetGUID(&MF_MT_SUBTYPE, kind)?;
        format.SetUINT64(&MF_MT_FRAME_SIZE, both(plan.width, plan.height))?;
        format.SetUINT64(&MF_MT_FRAME_RATE, both(plan.fps, 1))?;
        format.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, both(1, 1))?;
        format.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        // The colours of HD video, whatever the size of the copy.
        format.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        format.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        format.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        format.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(format)
    }
}

/// # Safety
///
/// Media Foundation must be running.
unsafe fn sound_format(kind: &GUID) -> Result<IMFMediaType> {
    // SAFETY: plain calls on a valid object.
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        format.SetGUID(&MF_MT_SUBTYPE, kind)?;
        format.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
        format.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
        format.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        if *kind == MFAudioFormat_PCM {
            format.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, CHANNELS * 2)?;
            format.SetUINT32(
                &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                SAMPLE_RATE * CHANNELS * 2,
            )?;
        }
        Ok(format)
    }
}

/// # Safety
///
/// Media Foundation must be running.
unsafe fn attributes() -> Result<IMFAttributes> {
    let mut attributes = None;
    // SAFETY: Windows fills in the value.
    unsafe { MFCreateAttributes(&mut attributes, 2)? };
    attributes.ok_or(Error::Stuck)
}

/// Media Foundation stores pairs as one large number.
fn both(first: u32, second: u32) -> u64 {
    u64::from(first) << 32 | u64::from(second)
}

fn halves(both: u64) -> (u32, u32) {
    ((both >> 32) as u32, both as u32)
}

/// How long a video lasts.
pub fn length(source: &Path) -> Result<Duration> {
    let _runtime = Runtime::start()?;
    // SAFETY: Media Foundation runs until the end of this function.
    let about = unsafe { About::read(source)? };
    Ok(Duration::from_secs_f64(about.seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn clip(seconds: f64) -> About {
        About {
            width: 1920,
            height: 1080,
            fps: 60.0,
            seconds,
        }
    }

    #[test]
    fn long_clips_get_a_smaller_picture() {
        let plan = |seconds| Plan::new(&clip(seconds), 10e6, true);
        let short = plan(10.0).unwrap();
        assert_eq!((short.width, short.height, short.fps), (1920, 1080, 60));
        let half_minute = plan(30.0).unwrap();
        assert_eq!((half_minute.width, half_minute.height), (1280, 720));
        let long = plan(180.0).unwrap();
        assert_eq!((long.width, long.height, long.fps), (640, 360, 30));
        assert!(matches!(plan(600.0), Err(Error::TooLong)));
    }

    #[test]
    fn mixing_adds_up_without_wrapping() {
        let mut mixed = vec![1, 2, 3];
        add(&mut mixed, 2, &[10, i16::MAX]);
        add(&mut mixed, 3, &[5, 6]);
        assert_eq!(mixed, [1, 2, 13, i16::MAX, 6]);
    }
}
