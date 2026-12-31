//! Measures the two parts that work on every frame or on every save, with a
//! 30 second clip at 60 frames per second and 20 Mbps:
//! `cargo bench -p lookback-mux`

use std::{hint::black_box, io, time::Duration};

use criterion::{Criterion, criterion_group, criterion_main};
use lookback_buffer::{Packet, RingBuffer};
use lookback_mux::{Video, write_mp4};

const FPS: u64 = 60;
const CLIP: Duration = Duration::from_secs(30);
const FRAME_BYTES: usize = 20_000_000 / 8 / FPS as usize;

/// Just enough of a sequence and picture parameter set.
const PARAMETER_SETS: &[u8] = &[0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 0, 0, 1, 0x68, 1, 2];

fn packet(number: u64) -> Packet {
    let keyframe = number.is_multiple_of(FPS);
    let mut data = vec![0x55; FRAME_BYTES];
    data[..5].copy_from_slice(&[0, 0, 0, 1, if keyframe { 0x65 } else { 0x41 }]);
    Packet {
        data: data.into(),
        time: Duration::from_secs(1) * number as u32 / FPS as u32,
        keyframe,
    }
}

fn measure(criterion: &mut Criterion) {
    let mut buffer = RingBuffer::new(CLIP, usize::MAX);
    let mut number = 0;
    while number < 40 * FPS {
        buffer.push(packet(number));
        number += 1;
    }

    let next = packet(1);
    criterion.bench_function("keep one frame", |b| {
        b.iter(|| {
            let mut packet = next.clone();
            packet.keyframe = number.is_multiple_of(FPS);
            packet.time = Duration::from_secs(1) * number as u32 / FPS as u32;
            number += 1;
            buffer.push(packet);
        });
    });

    // Recording waits while this runs, so it must be far below one frame's time.
    criterion.bench_function("take a clip out of memory", |b| {
        b.iter(|| black_box(buffer.clip(CLIP)));
    });

    let packets: Vec<Packet> = (0..30 * FPS).map(packet).collect();
    criterion.bench_function("write an MP4, without the disk", |b| {
        b.iter(|| {
            let video = Video {
                packets: &packets,
                width: 1920,
                height: 1080,
                frame_duration: Duration::from_secs(1) / FPS as u32,
                parameter_sets: PARAMETER_SETS,
            };
            write_mp4(&mut io::sink(), video, &[]).unwrap();
        });
    });
}

criterion_group!(benches, measure);
criterion_main!(benches);
