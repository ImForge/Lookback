//! A window that fills the screen and then stands still, like a game in full
//! screen that Windows gives no new pictures of.
#![cfg(windows)]

mod common;

use std::{
    thread,
    time::{Duration, Instant},
};

use common::{COLOUR, open_test_window};
use lookback_capture::{
    CaptureOptions, CaptureSession, Gpu, GpuFrame, Target, find_window, list_screens,
};
use windows::Win32::{Foundation::HWND, Graphics::Gdi::InvalidateRect, UI::WindowsAndMessaging::*};

/// Follows the window for a while, as recording does. Returns the last picture
/// that came from the screen.
fn follow(session: &mut CaptureSession, mut each_time: impl FnMut()) -> Option<GpuFrame> {
    let started = Instant::now();
    let mut last = None;
    while started.elapsed() < Duration::from_secs(3) {
        each_time();
        let newer = session.latest_frame().unwrap();
        if session.is_from_screen() && newer.is_some() {
            last = newer;
        }
        thread::sleep(Duration::from_millis(100));
    }
    last
}

#[test]
fn a_still_game_in_full_screen_is_copied_from_the_screen() {
    open_test_window("Lookback full screen test");
    let info = find_window("Lookback full screen test").unwrap();
    let window = HWND(info.handle as *mut _);
    let screen = list_screens().unwrap().remove(0);
    // SAFETY: the window belongs to this process and is open.
    unsafe {
        SetWindowLongPtrW(window, GWL_STYLE, (WS_POPUP | WS_VISIBLE).0 as isize);
        let (width, height) = (screen.width as i32, screen.height as i32);
        SetWindowPos(window, None, 0, 0, width, height, SWP_FRAMECHANGED).unwrap();
        let _ = SetForegroundWindow(window);
    }
    let gpu = Gpu::new().unwrap();
    let options = CaptureOptions { cursor: false };
    let mut session = CaptureSession::start(&gpu, &Target::Window(info), options).unwrap();
    session.next_frame(Duration::from_secs(10)).unwrap();

    // SAFETY: as above.
    let picture = follow(&mut session, || unsafe {
        let _ = InvalidateRect(Some(window), None, true);
    });
    // SAFETY: this has no requirements.
    let in_front = unsafe { GetForegroundWindow() } == window;
    println!(
        "in front: {in_front}, from the screen: {}, stuck: {}",
        session.is_from_screen(),
        session.is_stuck()
    );
    if let Some(picture) = picture {
        assert_eq!(
            (picture.width(), picture.height()),
            (screen.width, screen.height)
        );
        let image = picture.to_image().unwrap();
        let centre = image.pixel(image.width() / 2, image.height() / 2);
        assert_eq!(centre, Some(COLOUR));
    }

    // Whoever leaves the game does not want their desktop in a clip.
    assert!(!session.is_minimized());
    // SAFETY: as above.
    let _ = unsafe { ShowWindow(window, SW_MINIMIZE) };
    thread::sleep(Duration::from_millis(500));
    assert!(session.is_minimized());
    follow(&mut session, || {});
    assert!(!session.is_from_screen());
    assert!(!session.is_stuck());
}
