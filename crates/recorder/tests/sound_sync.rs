//! Compresses a click at a known moment, writes it into an MP4, and measures
//! where Windows' own reader hears it. This catches sound that is early or
//! late because of how the encoder and the file format work.
#![cfg(windows)]

use std::{path::Path, time::Duration};

use lookback_audio::{BLOCK_FRAMES, SAMPLE_RATE, Timeline};
use lookback_buffer::Packet;
use lookback_encode::AacEncoder;
use lookback_mux::{Audio, Video, write_mp4};
use windows::{Win32::Media::MediaFoundation::*, core::HSTRING};

/// Decodes the first sound track. Returns when the sound first gets loud.
fn first_loud_moment(path: &Path) -> Duration {
    // SAFETY: buffers are only read while locked, and within their length.
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None).unwrap();
        let stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        let format = MFCreateMediaType().unwrap();
        format
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .unwrap();
        format.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).unwrap();
        format.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).unwrap();
        reader.SetCurrentMediaType(stream, None, &format).unwrap();

        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader
                .ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
                .unwrap();
            assert_eq!(
                flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32,
                0,
                "the click is missing"
            );
            let Some(sample) = sample else { continue };
            let buffer = sample.ConvertToContiguousBuffer().unwrap();
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length)).unwrap();
            let samples = std::slice::from_raw_parts(data.cast::<i16>(), length as usize / 2);
            let loud = samples.iter().position(|s| s.unsigned_abs() > 8000);
            buffer.Unlock().unwrap();
            if let Some(at) = loud {
                let inside = Duration::from_secs(at as u64 / 2) / SAMPLE_RATE;
                return Duration::from_nanos(time as u64 * 100) + inside;
            }
        }
    }
}

#[test]
fn sound_is_heard_at_the_right_moment() {
    // A 1000 Hz tone from 2.5 s, in a recording that starts at zero.
    let tone: Vec<i16> = (0..SAMPLE_RATE / 5)
        .flat_map(|n| {
            let turn = n as f32 * 1000.0 / SAMPLE_RATE as f32 * std::f32::consts::TAU;
            [(turn.sin() * 20_000.0) as i16; 2]
        })
        .collect();
    let mut timeline = Timeline::default();
    timeline.push(Duration::from_millis(2500), &tone);
    timeline.silence_until(Duration::from_secs(5));

    let mut encoder = AacEncoder::new().unwrap();
    let mut sound = Vec::new();
    let mut blocks = 0;
    while let Some(block) = timeline.next_block() {
        encoder
            .encode(block.time, &block.samples, &mut sound)
            .unwrap();
        blocks += 1;
    }
    println!("{blocks} blocks in, {} packets out", sound.len());
    assert!(blocks - sound.len() <= 3);

    // The clip starts at 1.51 s, which is in the middle of a sound block.
    let start = Duration::from_millis(1510);
    let block = Duration::from_secs(BLOCK_FRAMES as u64) / SAMPLE_RATE;
    let first = sound.iter().rposition(|p| p.time <= start).unwrap();
    assert!(start - sound[first].time < block);

    // The picture does not matter here, so it is a made up keyframe.
    let video = [Packet {
        data: [
            0, 0, 1, 0x67, 100, 0, 42, 1, 0, 0, 1, 0x68, 0xee, 1, 0, 0, 1, 0x65, 1,
        ]
        .into(),
        time: start,
        keyframe: true,
    }];
    let path = std::env::temp_dir().join("lookback-sound-test.mp4");
    write_mp4(
        &mut std::fs::File::create(&path).unwrap(),
        Video {
            packets: &video,
            width: 64,
            height: 64,
            frame_duration: Duration::from_secs(3),
            parameter_sets: &[],
        },
        &[Audio {
            packets: &sound[first..],
            name: "PC sound",
        }],
    )
    .unwrap();

    let heard = first_loud_moment(&path);
    let error = heard.as_secs_f64() - 0.99;
    println!("the tone is {:.1} ms late", error * 1000.0);
    // Some versions of Windows ignore the instruction to skip the start of the
    // first sound block. Sound is then late by less than one block, which is
    // still too little to notice.
    let ignored = (start - sound[first].time).as_secs_f64();
    assert!(
        error.abs() < 0.005 || (error - ignored).abs() < 0.005,
        "heard at {heard:?}, not at 0.99 s"
    );
}
