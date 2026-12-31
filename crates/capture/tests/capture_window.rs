//! Opens a real window filled with one colour, captures it and checks the
//! pixels. This runs the whole path: window list, GPU, capture and PNG.
#![cfg(windows)]

mod common;

use std::time::Duration;

use common::{COLOUR, open_test_window, use_real_pixels};
use lookback_capture::{CaptureOptions, CaptureSession, Gpu, Target, find_window, list_screens};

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
