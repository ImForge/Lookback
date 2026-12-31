//! Pictures of single moments in a video, for choosing where to cut.

use std::{path::Path, time::Duration};

use lookback_ui::Picture;
use windows::{
    Win32::{
        Media::MediaFoundation::{
            IMFMediaType, IMFSample, IMFSourceReader, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE,
            MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
            MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFCreateAttributes, MFCreateMediaType,
            MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_LITE, MFStartup,
            MFVideoFormat_RGB32,
        },
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, StructuredStorage::PROPVARIANT},
    },
    core::{GUID, HSTRING, Result},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Pictures get about this wide.
const WIDTH: usize = 640;

/// Returns the picture that is on screen at `time`, or the last one.
pub fn make(video: &Path, time: Duration) -> Option<Picture> {
    // SAFETY: Media Foundation is started before anything uses it. Starting it
    // more than once is allowed, and it stops with the program.
    let picture = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE).and_then(|()| read(video, time))
    };
    picture
        .inspect_err(|error| tracing::warn!(%error, "no picture of a moment"))
        .ok()
        .flatten()
}

/// # Safety
///
/// Media Foundation must have been started.
unsafe fn read(video: &Path, time: Duration) -> Result<Option<Picture>> {
    // SAFETY: every object stays alive while it is used.
    unsafe {
        let mut options = None;
        MFCreateAttributes(&mut options, 1)?;
        if let Some(options) = &options {
            // Lets Windows turn the colours of the video into those of pictures.
            options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(video), options.as_ref())?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(VIDEO, None, &format)?;

        // In steps of 100 ns. This goes to the keyframe before that time.
        let wanted = (time.as_nanos() / 100) as i64;
        reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(wanted))?;
        match frame_at(&reader, wanted)? {
            Some(sample) => picture(&sample, &reader.GetCurrentMediaType(VIDEO)?),
            None => Ok(None),
        }
    }
}

/// Reads on until the frame that is on screen at `wanted`.
///
/// # Safety
///
/// Media Foundation must have been started.
unsafe fn frame_at(reader: &IMFSourceReader, wanted: i64) -> Result<Option<IMFSample>> {
    let mut newest = None;
    loop {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        // SAFETY: Windows fills in the three values.
        unsafe {
            reader.ReadSample(
                VIDEO,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
        }
        if let Some(sample) = sample {
            // Half a millisecond, because times in files are rounded.
            if time > wanted + 5_000 && newest.is_some() {
                return Ok(newest);
            }
            newest = Some(sample);
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(newest);
        }
    }
}

/// # Safety
///
/// `sample` must hold a frame in `format`, which must be RGB32.
unsafe fn picture(sample: &IMFSample, format: &IMFMediaType) -> Result<Option<Picture>> {
    // SAFETY: the data is only read while it is locked, and within its length.
    unsafe {
        let size = format.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (width, height) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
        // Negative if the last row comes first.
        let stride = format
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map_or(width as i32 * 4, |stride| stride as i32);
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut length) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let data = std::slice::from_raw_parts(data, length as usize);
        let picture = shrink(data, width, height, stride);
        buffer.Unlock()?;
        Ok(picture)
    }
}

/// Makes the picture smaller by taking the average of small squares, and puts
/// red first.
fn shrink(data: &[u8], width: usize, height: usize, stride: i32) -> Option<Picture> {
    let row_bytes = stride.unsigned_abs() as usize;
    if width == 0 || height == 0 || row_bytes < width * 4 || data.len() < row_bytes * height {
        return None;
    }
    let step = (width / WIDTH).clamp(1, height);
    let (small_width, small_height) = (width / step, height / step);
    let mut rgba = Vec::with_capacity(small_width * small_height * 4);
    for y in 0..small_height {
        for x in 0..small_width {
            let mut sum = [0_usize; 3];
            for row in y * step..(y + 1) * step {
                let row = if stride < 0 { height - 1 - row } else { row };
                for column in x * step..(x + 1) * step {
                    let pixel = &data[row * row_bytes + column * 4..][..3];
                    for (sum, value) in sum.iter_mut().zip(pixel) {
                        *sum += usize::from(*value);
                    }
                }
            }
            let [blue, green, red] = sum.map(|sum| (sum / (step * step)) as u8);
            rgba.extend([red, green, blue, 255]);
        }
    }
    Some(Picture {
        width: small_width,
        height: small_height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of red above green, then one second of blue.
    const VIDEO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/colours.mp4");

    /// Whether the pixel at this part of the picture is mostly this channel.
    fn is(picture: &Picture, y: usize, channel: usize) -> bool {
        let row = picture.height * y / 4;
        let at = (row * picture.width + picture.width / 2) * 4;
        let pixel = &picture.rgba[at..at + 3];
        (0..3).all(|i| (pixel[i] > 180) == (i == channel))
    }

    #[test]
    fn shows_the_asked_moment_the_right_way_up() {
        let at = |millis| make(Path::new(VIDEO), Duration::from_millis(millis)).unwrap();
        for millis in [0, 500, 900] {
            let picture = at(millis);
            assert_eq!((picture.width, picture.height), (160, 128));
            assert!(is(&picture, 1, 0), "red above at {millis} ms");
            assert!(is(&picture, 3, 1), "green below at {millis} ms");
        }
        for millis in [1000, 1500, 1950] {
            assert!(is(&at(millis), 1, 2), "blue at {millis} ms");
        }
        assert!(make(Path::new("missing.mp4"), Duration::ZERO).is_none());
    }

    #[test]
    fn large_pictures_get_smaller() {
        let data = [10, 20, 30, 0].repeat(1920 * 1080);
        let picture = shrink(&data, 1920, 1080, -1920 * 4).unwrap();
        assert_eq!((picture.width, picture.height), (640, 360));
        assert_eq!(picture.rgba[..4], [30, 20, 10, 255]);
        assert!(shrink(&data[1..], 1920, 1080, 1920 * 4).is_none());
    }
}
