use std::time::Duration;

use lookback_buffer::Packet;
use lookback_mux::{Error, VideoInfo, write_mp4};

const INFO: VideoInfo = VideoInfo {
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
    let mut file = Vec::new();
    write_mp4(&mut file, INFO, &packets).unwrap();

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
fn refuses_clips_that_could_not_play() {
    let write = |info, packets: &[Packet]| write_mp4(&mut Vec::new(), info, packets);
    let keyframe = packet(0, &[0x65, 1]);
    let bare = VideoInfo {
        parameter_sets: &[],
        ..INFO
    };

    assert!(matches!(write(INFO, &[]), Err(Error::Empty)));
    assert!(matches!(
        write(INFO, &[packet(0, &[0x41, 1])]),
        Err(Error::NoKeyframe)
    ));
    assert!(matches!(
        write(bare, &[keyframe]),
        Err(Error::NoParameterSets)
    ));
}
