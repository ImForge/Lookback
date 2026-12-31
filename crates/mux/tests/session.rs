use std::{fs::File, io::Cursor, time::Duration};

use lookback_buffer::Packet;
use lookback_mux::{Error, Movie, SessionFormat, SessionWriter, Starts, recover};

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

/// Starts 10 ms before the video.
fn sound(n: u32) -> Packet {
    Packet {
        data: [n as u8, 1].into(),
        time: Duration::from_millis(6990) + Duration::from_secs(1024) * n / 48_000,
        keyframe: true,
    }
}

fn writer<W: std::io::Write + std::io::Seek>(out: W) -> SessionWriter<W> {
    let format = SessionFormat {
        width: 1920,
        height: 1080,
        frame_duration: Duration::from_secs(1) / FPS,
        parameter_sets: vec![0, 0, 0, 1, 0x67, 100, 0, 42, 0, 0, 0, 1, 0x68, 0xee],
        sound: vec!["PC sound".to_owned(), "Microphone".to_owned()],
    };
    SessionWriter::new(out, format, &frame(0)).unwrap()
}

/// Pushes `seconds` of video and one sound track that lags behind, as in real
/// recordings. The microphone never says anything.
fn record<W: std::io::Write + std::io::Seek>(writer: &mut SessionWriter<W>, seconds: u32) {
    // From before the video, so these are left out.
    for early in (1..15).rev() {
        let mut packet = sound(0);
        packet.time -= Duration::from_secs(1024) * early / 48_000;
        writer.push(1, packet).unwrap();
    }
    let mut heard = 0;
    for n in 0..seconds * FPS {
        writer.push(0, frame(n)).unwrap();
        while sound(heard).time + Duration::from_millis(300) < frame(n).time {
            writer.push(1, sound(heard)).unwrap();
            heard += 1;
        }
    }
}

fn read_all(file: impl std::io::Read + std::io::Seek) -> Movie {
    Movie::read(file, Duration::ZERO, Duration::MAX).unwrap()
}

fn check(movie: &Movie, seconds: u32) {
    assert_eq!(movie.video.len() as u32, seconds * FPS);
    for (n, packet) in (0..).zip(&movie.video) {
        assert_eq!(packet.data, frame(n).data);
        assert_eq!(packet.keyframe, frame(n).keyframe);
        let expected = Duration::from_millis(10) + frame(n).time - frame(0).time;
        assert!(
            packet.time.abs_diff(expected) < Duration::from_micros(50),
            "frame {n} at {:?}, not {expected:?}",
            packet.time
        );
    }
    assert_eq!(movie.sound.len(), 1, "empty tracks are left out");
    let (name, packets) = &movie.sound[0];
    assert_eq!(name, "PC sound");
    assert!(packets.len() as u32 > (seconds - 2) * 46);
    for (n, packet) in (0..).zip(packets) {
        assert_eq!(packet.data, sound(n).data);
        let expected = sound(n).time - sound(0).time;
        assert!(packet.time.abs_diff(expected) < Duration::from_micros(50));
    }
}

#[test]
fn a_finished_session_is_a_normal_clip() {
    let mut file = Cursor::new(Vec::new());
    let mut session = writer(&mut file);
    record(&mut session, 11);
    let promised = session.bytes();
    let length = session.finish().unwrap();
    assert_eq!(length.as_millis(), 11_000);
    let bytes = file.get_ref().len() as u64;
    assert!(bytes <= promised + 4096, "{bytes} and not {promised}");

    file.set_position(0);
    check(&read_all(&mut file), 11);
    file.set_position(0);
    let starts = Starts::read(&mut file).unwrap();
    assert_eq!(starts.times.len(), 11);

    // Only the wanted part is read.
    file.set_position(0);
    let part = Movie::read(&mut file, Duration::from_secs(5), Duration::from_secs(7)).unwrap();
    assert_eq!(part.video.len() as u32, 2 * FPS);
    assert_eq!(part.video[0].data, frame(5 * FPS).data);
}

#[test]
fn a_session_survives_a_crash() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("session");
    let mut session = writer(File::create(&path).unwrap());
    record(&mut session, 11);
    // The crash: `finish` is never called, and the last part is half written.
    drop(session);
    let file = File::options().read(true).write(true).open(&path).unwrap();
    let complete = file.metadata().unwrap().len();
    file.set_len(complete - 1).unwrap();

    assert_eq!(recover(&file).unwrap().as_millis(), 8000);
    check(&read_all(File::open(&path).unwrap()), 8);
    assert!(recover(&file).is_err(), "it is a normal clip now");
}

#[test]
fn nothing_can_be_made_of_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("session");
    let mut session = writer(File::create(&path).unwrap());
    record(&mut session, 1);
    drop(session);
    let file = File::options().read(true).write(true).open(&path).unwrap();
    assert!(recover(&file).is_err());
    let session = writer(Cursor::new(Vec::new()));
    assert!(matches!(session.finish(), Err(Error::Empty)));
}
