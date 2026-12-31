//! Records a real window, saves a clip, then opens it with Windows' own video
//! reader and checks every frame. This is the whole path of the app apart from
//! the hotkey.
#![cfg(windows)]

#[path = "../../capture/tests/common/mod.rs"]
mod common;

use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

use common::{COLOUR, open_test_window};
use lookback_capture::{Target, WindowInfo, find_window};
use lookback_recorder::{Recorder, Settings, Talk, Voice};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Media::MediaFoundation::*,
        System::Com::CoIncrementMTAUsage,
        UI::WindowsAndMessaging::*,
    },
    core::HSTRING,
};

const FPS: u32 = 30;

fn resize(window: &WindowInfo, width: i32, height: i32) {
    // SAFETY: the window belongs to this process and is open.
    unsafe {
        SetWindowPos(
            HWND(window.handle as *mut _),
            None,
            0,
            0,
            width,
            height,
            SWP_NOMOVE | SWP_NOZORDER,
        )
        .unwrap();
    }
}

fn close(window: &WindowInfo) {
    // SAFETY: the window belongs to this process and is open.
    unsafe {
        PostMessageW(
            Some(HWND(window.handle as *mut _)),
            WM_CLOSE,
            WPARAM(0),
            LPARAM(0),
        )
        .unwrap();
    }
}

/// A decoded frame: when it is shown, and the brightness and two colour values
/// in its centre.
struct Decoded {
    time: Duration,
    centre: [u8; 3],
}

/// Decodes a file the way Windows' own video apps do.
fn decode(path: &Path) -> Vec<Decoded> {
    let mut frames = Vec::new();
    // SAFETY: buffers are only read while locked, and within their length.
    unsafe {
        CoIncrementMTAUsage().unwrap();
        MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None).unwrap();
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let format = MFCreateMediaType().unwrap();
        format
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .unwrap();
        format.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).unwrap();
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
            if let Some(sample) = sample {
                let size = reader
                    .GetCurrentMediaType(stream)
                    .unwrap()
                    .GetUINT64(&MF_MT_FRAME_SIZE)
                    .unwrap();
                let width = (size >> 32) as usize;
                let buffer = sample.ConvertToContiguousBuffer().unwrap();
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length)).unwrap();
                let data = std::slice::from_raw_parts(data, length as usize);
                // NV12: a full plane of brightness, then half as much colour.
                let height = data.len() * 2 / 3 / width;
                let (x, y) = (width / 4 * 2, height / 4 * 2);
                let colour = width * height + y / 2 * width + x;
                frames.push(Decoded {
                    time: Duration::from_nanos(time as u64 * 100),
                    centre: [data[y * width + x], data[colour], data[colour + 1]],
                });
                buffer.Unlock().unwrap();
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return frames;
            }
        }
    }
}

/// The BT.709 limited range formula that HD video uses.
fn to_video_colour([r, g, b]: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = [r, g, b].map(|value| f32::from(value) / 255.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [
        16.0 + 219.0 * y,
        128.0 + 224.0 * (b - y) / 1.8556,
        128.0 + 224.0 * (r - y) / 1.5748,
    ]
}

#[test]
fn leaves_out_the_time_that_the_window_is_minimized() {
    open_test_window("Lookback minimized test");
    let window = find_window("Lookback minimized test").unwrap();
    let show = |how| {
        // SAFETY: the window belongs to this process and is open.
        let _ = unsafe { ShowWindow(HWND(window.handle as *mut _), how) };
    };
    let settings = Settings {
        length: Duration::from_secs(30),
        max_bytes: usize::MAX,
        fps: FPS,
        bits_per_second: 4_000_000,
        max_height: 2160,
        cursor: false,
        pc_sound: false,
        voice_chat: false,
        microphone: false,
        microphone_name: String::new(),
        voice: Voice::Together(Talk::Always),
        reduce_noise: false,
    };
    let recorder = Recorder::start(&Target::Window(window.clone()), settings.clone()).unwrap();
    let length = || recorder.clip(settings.length).unwrap().length();
    thread::sleep(Duration::from_secs(3));
    show(SW_MINIMIZE);
    thread::sleep(Duration::from_secs(2));
    let paused = length();
    thread::sleep(Duration::from_secs(3));
    assert_eq!(length(), paused, "nothing is added");
    assert!(!recorder.size_changed());
    show(SW_RESTORE);
    thread::sleep(Duration::from_secs(3));
    let after = length().as_secs_f32();
    println!("{paused:?}, then {after} s");
    // About 6 of the 11 seconds, and up to one more on both sides.
    assert!((5.0..8.5).contains(&after), "{after} s");
    recorder.stop().unwrap();
}

#[test]
fn saved_clip_plays_and_holds_the_last_seconds() {
    // Shown when the test fails, for example to see which encoders were tried.
    tracing_subscriber::fmt().with_test_writer().init();

    open_test_window("Lookback recorder test");
    let window = find_window("Lookback recorder test").unwrap();
    let settings = Settings {
        length: Duration::from_secs(2),
        max_bytes: usize::MAX,
        fps: FPS,
        bits_per_second: 4_000_000,
        max_height: 2160,
        cursor: false,
        pc_sound: true,
        voice_chat: false,
        microphone: false,
        microphone_name: String::new(),
        voice: Voice::Together(Talk::Always),
        reduce_noise: false,
    };
    let mut recorder = Recorder::start(&Target::Window(window.clone()), settings.clone()).unwrap();

    // Players of windowed games resize the window, so do that halfway.
    thread::sleep(Duration::from_secs(2));
    assert!(!recorder.size_changed());
    let folder = std::env::temp_dir().join("lookback-recorder-test");
    std::fs::create_dir_all(&folder).unwrap();
    let session = folder.join("session.mp4.recording");
    let _ = std::fs::remove_file(&session);
    recorder.start_session(&session, u64::MAX).unwrap();
    resize(&window, 500, 300);
    thread::sleep(Duration::from_secs(4));
    assert!(recorder.is_running());
    assert!(recorder.size_changed());

    let path = folder.join("clip.mp4");
    let clip = recorder.clip(settings.length).unwrap();
    clip.write(&path).unwrap();

    // Recording must end by itself when the window closes.
    close(&window);
    let asked = Instant::now();
    while recorder.is_running() {
        assert!(asked.elapsed() < Duration::from_secs(5), "still recording");
        thread::sleep(Duration::from_millis(50));
    }
    assert!(recorder.is_session_running());
    let end = recorder.stop_session().unwrap().unwrap();
    recorder.stop().unwrap();

    let finished = folder.join("session.mp4");
    std::fs::rename(&session, &finished).unwrap();
    let whole = decode(&finished);
    std::fs::remove_file(&finished).unwrap();
    println!("a session of {end:?} has {} frames", whole.len());
    assert!(!end.full);
    assert!((4..8).contains(&end.length.as_secs()));
    let last = whole.last().unwrap().time;
    assert!(last.abs_diff(end.length) < Duration::from_millis(500));

    let bytes = path.metadata().unwrap().len();
    assert!(bytes <= clip.max_bytes(), "{bytes}");
    // Clips start on a keyframe, and there is one every second.
    let length = clip.length().as_secs_f32();
    assert!((2.0..3.2).contains(&length), "{length} s");

    let frames = decode(&path);
    // It can hold sound from the PC that runs the test, so do not leave it.
    std::fs::remove_file(&path).unwrap();
    let expected = to_video_colour(COLOUR);
    for frame in &frames {
        for (value, expected) in frame.centre.iter().zip(expected) {
            assert!(
                (f32::from(*value) - expected).abs() < 6.0,
                "{:?} is not {expected:?} at {:?}",
                frame.centre,
                frame.time
            );
        }
    }
    assert_eq!(frames[0].time, Duration::ZERO);
    // A slow test machine may skip some frames, but not most of them.
    let full = length * FPS as f32;
    let count = frames.len() as f32;
    assert!(
        count > full * 0.5 && count < full + 2.0,
        "{count} of {full}"
    );
}
