use std::time::Duration;

use lookback_buffer::Packet;
use lookback_mux::{Audio, Error, Video, write_mp4};

const VIDEO: Video = Video {
    packets: &[],
    width: 64,
    height: 48,
    frame_duration: Duration::from_millis(20),
    parameter_sets: &[0, 0, 1, 0x67, 100, 0, 42, 0, 0, 1, 0x68, 0xee],
};

fn packet(millis: u64, unit: &[u8]) -> Packet {
    Packet {
        data: [&[0, 0, 0, 1], unit].concat().into(),
        time: Duration::from_millis(millis),
        keyframe: unit[0] == 0x65,
    }
}

/// Returns the content of the first box found by following `path`.
fn find<'a>(mut data: &'a [u8], path: &[&str]) -> &'a [u8] {
    for name in path {
        loop {
            let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
            if &data[4..8] == name.as_bytes() {
                data = &data[8..size];
                break;
            }
            data = &data[size..];
        }
    }
    data
}

fn numbers(data: &[u8]) -> Vec<u32> {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|&bytes| u32::from_be_bytes(bytes))
        .collect()
}

#[test]
fn index_describes_the_frames() {
    let packets = [
        packet(500, &[0x65, 1, 2]),
        packet(520, &[0x41, 3]),
        packet(560, &[0x65, 4]),
    ];
    let video = Video {
        packets: &packets,
        ..VIDEO
    };
    let mut file = Vec::new();
    write_mp4(&mut file, video, &[]).unwrap();

    let table = find(&file, &["moov", "trak", "mdia", "minf", "stbl"]);
    // Durations are in 1/90000 s: 20 ms, then 40 ms, then the 20 ms default.
    assert_eq!(
        numbers(find(table, &["stts"])),
        [0, 3, 1, 1800, 1, 3600, 1, 1800]
    );
    assert_eq!(numbers(find(table, &["stss"])), [0, 2, 1, 3]);
    assert_eq!(numbers(find(table, &["stsz"])), [0, 0, 3, 7, 6, 6]);

    let start = numbers(find(table, &["stco"]))[2] as usize;
    assert_eq!(file[start..start + 7], [0, 0, 0, 3, 0x65, 1, 2]);
    assert_eq!(find(&file, &["mdat"]).len(), 19);
}

#[test]
fn sound_is_lined_up_and_mixed_in() {
    // Two seconds of video from 1.0 s, with one frame per second.
    let frames = [packet(1000, &[0x65, 1]), packet(2000, &[0x65, 2])];
    let video = Video {
        packets: &frames,
        frame_duration: Duration::from_secs(1),
        ..VIDEO
    };
    // Sound from 0.99 s, in blocks of 1024 frames at 48000 per second.
    let sound: Vec<Packet> = (0..100)
        .map(|n| Packet {
            data: [n as u8].into(),
            time: Duration::from_millis(990) + Duration::from_secs(1024 * n) / 48_000,
            keyframe: true,
        })
        .collect();
    let audio = Audio {
        packets: &sound,
        name: "PC sound",
        encoder_delay: 1000,
    };
    let mut file = Vec::new();
    write_mp4(&mut file, video, &[audio]).unwrap();

    // Skip the first track to get to the sound.
    let tracks = &find(&file, &["moov"])[108..];
    let first = u32::from_be_bytes(tracks[..4].try_into().unwrap()) as usize;
    let track = find(&tracks[first..], &["trak"]);

    // Skips 10 ms (480 frames) and the encoder's delay, then plays 2 s.
    let edit = numbers(find(track, &["edts", "elst"]));
    assert_eq!(edit, [0, 1, 2000, 480 + 1000, 0x1_0000]);

    let table = find(track, &["mdia", "minf", "stbl"]);
    assert_eq!(numbers(find(table, &["stts"])), [0, 1, 100, 1024]);
    // Block 47 is the first to start in the second second, block 94 in the
    // third: 47 blocks, 47 blocks, 6 blocks.
    assert_eq!(numbers(find(table, &["stsc"])), [0, 2, 1, 47, 1, 3, 6, 1]);

    // In the file: frame 1, sound, frame 2, sound, the rest of the sound.
    let data = find(&file, &["mdat"]);
    assert_eq!(data[..7], [0, 0, 0, 2, 0x65, 1, 0]);
    assert_eq!(data[6 + 47..][..7], [0, 0, 0, 2, 0x65, 2, 47]);
    assert_eq!(data.len(), 12 + 100);
}

#[test]
fn refuses_clips_that_could_not_play() {
    let write = |video| write_mp4(&mut Vec::new(), video, &[]);
    let keyframe = [packet(0, &[0x65, 1])];
    let other = [packet(0, &[0x41, 1])];

    assert!(matches!(write(VIDEO), Err(Error::Empty)));
    let video = Video {
        packets: &other,
        ..VIDEO
    };
    assert!(matches!(write(video), Err(Error::NoKeyframe)));
    let video = Video {
        packets: &keyframe,
        parameter_sets: &[],
        ..VIDEO
    };
    assert!(matches!(write(video), Err(Error::NoParameterSets)));
}
