use std::{io::Cursor, time::Duration};

use lookback_buffer::Packet;
use lookback_mux::{Audio, Error, Movie, Starts, Video, write_mp4};

const FPS: u32 = 60;

fn frame(n: u32) -> Packet {
    let keyframe = n.is_multiple_of(FPS);
    let kind = if keyframe { 0x65 } else { 0x41 };
    Packet {
        data: [0, 0, 0, 1, kind, n as u8, (n >> 8) as u8 + 1].into(),
        time: Duration::from_secs(7) + Duration::from_secs(1) * n / FPS,
        keyframe,
    }
}

/// Five seconds of video, and sound that starts 10 ms earlier.
fn clip() -> Vec<u8> {
    let frames: Vec<Packet> = (0..5 * FPS).map(frame).collect();
    let sound: Vec<Packet> = (0..240)
        .map(|n| Packet {
            data: [n as u8, 1].into(),
            time: Duration::from_millis(6990) + Duration::from_secs(1024 * n) / 48_000,
            keyframe: true,
        })
        .collect();
    let video = Video {
        packets: &frames,
        width: 1920,
        height: 1080,
        frame_duration: Duration::from_secs(1) / FPS,
        parameter_sets: &[0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 0, 1, 0x68, 0xee],
    };
    let audio = Audio {
        packets: &sound,
        name: "PC sound",
    };
    write(video, &[audio])
}

fn write(video: Video, audio: &[Audio]) -> Vec<u8> {
    let mut file = Vec::new();
    write_mp4(&mut file, video, audio).unwrap();
    file
}

/// Rounded, because a frame does not last a whole number of nanoseconds.
fn millis(time: Duration) -> u64 {
    (time.as_secs_f64() * 1000.0).round() as u64
}

#[test]
fn a_clip_survives_reading_and_writing_exactly() {
    let file = clip();
    let movie = Movie::read(&file).unwrap();
    assert_eq!((movie.width, movie.height), (1920, 1080));
    assert_eq!(movie.sound[0].0, "PC sound");
    assert_eq!(millis(movie.length()), 5000);
    assert!(write(movie.as_video(), &movie.as_audio()) == file);
}

#[test]
fn cutting_keeps_the_right_frames_and_their_sound() {
    let mut movie = Movie::read(&clip()).unwrap();
    let start = movie.keep(Duration::from_millis(2500), Duration::from_millis(4000));
    // The keyframe before 2.5 s is at 2 s.
    assert_eq!(start, Duration::from_secs(2));
    assert_eq!(movie.video.len() as u32, 2 * FPS);
    assert_eq!(movie.video[0].data, frame(2 * FPS).data);
    assert_eq!(millis(movie.length()), 2000);

    let sound = &movie.sound[0].1;
    let (video_start, sound_start) = (movie.video[0].time, sound[0].time);
    assert!(sound_start <= video_start, "sound is there from the start");
    assert!(video_start - sound_start < Duration::from_millis(22));
    // Block n started at n * 21.3 ms - 10 ms of the first clip.
    assert_eq!(sound[0].data[0], 94);

    // The result is a proper clip again.
    let again = Movie::read(&write(movie.as_video(), &movie.as_audio())).unwrap();
    assert_eq!(again.video.len(), movie.video.len());
}

#[test]
fn the_index_alone_tells_where_a_clip_can_begin() {
    let starts = Starts::read(Cursor::new(clip())).unwrap();
    assert_eq!(starts.times, [0, 1, 2, 3, 4].map(Duration::from_secs));
    assert_eq!(millis(starts.length), 5000);
    assert_eq!(starts.sound, ["PC sound"]);
    assert!(Starts::read(Cursor::new([0; 64])).is_err());
}

#[test]
fn an_empty_choice_still_gives_a_clip() {
    let mut movie = Movie::read(&clip()).unwrap();
    movie.keep(Duration::from_secs(3), Duration::from_secs(3));
    assert_eq!(movie.video.len(), 1);
    write(movie.as_video(), &movie.as_audio());
}

#[test]
fn damaged_files_are_refused_without_a_crash() {
    let file = clip();
    assert!(matches!(Movie::read(&[]), Err(Error::Unknown)));
    assert!(matches!(Movie::read(&file[..5000]), Err(Error::Unknown)));
    // Whatever single byte of the index is wrong, nothing may panic.
    for at in 0..6000.min(file.len()) {
        let mut damaged = file.clone();
        damaged[at] ^= 0xff;
        let _ = Movie::read(&damaged);
    }
}
