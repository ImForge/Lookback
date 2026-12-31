//! Opens a real window filled with one colour, captures it and checks the
//! pixels. This runs the whole path: window list, GPU, capture and PNG.
#![cfg(windows)]

mod common;

use std::{
    thread,
    time::{Duration, Instant},
};

use common::{COLOUR, open_test_window, use_real_pixels};
use lookback_capture::{CaptureOptions, CaptureSession, Gpu, Target, find_window, list_screens};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        SW_MINIMIZE, SW_RESTORE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, ShowWindow,
    },
};

#[test]
fn captured_window_has_the_right_colour() {
    open_test_window("Lookback capture test");
    let window = find_window("LOOKBACK capture test").unwrap();
    let gpu = Gpu::new().unwrap();
    let options = CaptureOptions { cursor: false };
    let mut session = CaptureSession::start(&gpu, &Target::Window(window), options).unwrap();

    let frame = session.next_frame(Duration::from_secs(10)).unwrap();
    assert!(!frame.is_black().unwrap());
    let image = frame.to_image().unwrap();

    // Windows adds invisible resize borders, so only check the rough size.
    assert!((300..=400).contains(&image.width()), "{}", image.width());
    assert!((200..=300).contains(&image.height()), "{}", image.height());
    let centre = image.pixel(image.width() / 2, image.height() / 2);
    assert_eq!(centre, Some(COLOUR));

    let path = std::env::temp_dir().join("lookback-capture-test.png");
    image.save_png(&path).unwrap();
    assert!(path.metadata().unwrap().len() > 0);
}

#[test]
fn a_whole_screen_has_the_right_size() {
    use_real_pixels();
    let screens = list_screens().unwrap();
    let screen = screens.first().expect("there is a main screen");
    let gpu = Gpu::new().unwrap();
    let target = Target::Screen(screen.clone());
    let mut session = CaptureSession::start(&gpu, &target, CaptureOptions::default()).unwrap();
    let frame = session.next_frame(Duration::from_secs(10)).unwrap();
    assert_eq!(
        (frame.width(), frame.height()),
        (screen.width, screen.height)
    );
    assert!(!session.is_closed());
}

/// Pictures that were under way during a resize can still have the old size.
#[test]
fn pictures_are_never_larger_than_what_is_there() {
    open_test_window("Lookback resize test");
    let window = find_window("Lookback resize test").unwrap();
    let handle = HWND(window.handle as *mut _);
    let gpu = Gpu::new().unwrap();
    let target = Target::Window(window);
    let mut session = CaptureSession::start(&gpu, &target, CaptureOptions::default()).unwrap();

    let mut pictures = 0;
    for round in 0..80 {
        // SAFETY: the window belongs to this process and is open.
        unsafe {
            match round % 4 {
                0 => _ = ShowWindow(handle, SW_MINIMIZE),
                1 => _ = ShowWindow(handle, SW_RESTORE),
                n => {
                    let size = if n == 2 { 200 } else { 500 };
                    let how = SWP_NOMOVE | SWP_NOZORDER;
                    SetWindowPos(handle, None, 0, 0, size, size, how).unwrap();
                }
            }
        }
        let began = Instant::now();
        while began.elapsed() < Duration::from_millis(60) {
            if let Some(frame) = session.latest_frame().unwrap() {
                // Fails if the picture does not fit in its texture.
                frame.to_image().unwrap();
                pictures += 1;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
    println!("{pictures} pictures");
    assert!(pictures > 10, "only {pictures}");
}
