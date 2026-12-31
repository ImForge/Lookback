//! Opens a real window filled with one colour, captures it and checks the
//! pixels. This runs the whole path: window list, GPU, capture and PNG.
#![cfg(windows)]

mod common;

use std::{thread, time::Duration};

use common::{COLOUR, open_test_window, use_real_pixels};
use lookback_capture::{CaptureOptions, CaptureSession, Gpu, Target, find_window, list_screens};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Direct3D11::D3D11_TEXTURE2D_DESC,
    UI::WindowsAndMessaging::{SWP_NOMOVE, SWP_NOZORDER, SetWindowPos},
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

#[test]
fn a_growing_window_never_gives_more_than_its_texture_holds() {
    open_test_window("Lookback growing test");
    let window = find_window("Lookback growing test").unwrap();
    let handle = HWND(window.handle as *mut _);
    let gpu = Gpu::new().unwrap();
    let options = CaptureOptions { cursor: false };
    let mut session = CaptureSession::start(&gpu, &Target::Window(window), options).unwrap();
    session.next_frame(Duration::from_secs(10)).unwrap();

    let mut frames = 0;
    let mut last = (0, 0);
    for step in 0..200 {
        // SAFETY: the window belongs to this process and is open.
        unsafe {
            let (width, height) = (200 + step % 50 * 8, 150 + step % 50 * 6);
            let flags = SWP_NOMOVE | SWP_NOZORDER;
            SetWindowPos(handle, None, 0, 0, width, height, flags).unwrap();
        }
        // Look at different moments between two sizes.
        for _ in 0..4 {
            thread::sleep(Duration::from_millis(3));
            let Some(frame) = session.latest_frame().unwrap() else {
                continue;
            };
            frames += 1;
            let mut texture = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: the output pointer is valid.
            unsafe { frame.texture().GetDesc(&mut texture) };
            let (width, height) = (frame.width(), frame.height());
            last = (width, height);
            assert!(
                width <= texture.Width && height <= texture.Height,
                "{width}x{height} in {}x{}",
                texture.Width,
                texture.Height
            );
        }
    }

    // Skipped frames must not leave an old size behind once the window stands
    // still.
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(50));
        if let Some(frame) = session.latest_frame().unwrap() {
            last = (frame.width(), frame.height());
        }
    }
    println!("{frames} frames, the last one {last:?}");
    assert!(frames > 0);
    assert_eq!(last, session.size());
}
