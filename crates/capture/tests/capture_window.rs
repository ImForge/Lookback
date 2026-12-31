//! Opens a real window filled with one colour, captures it and checks the
//! pixels. This runs the whole path: window list, GPU, capture and PNG.
#![cfg(windows)]

use std::{sync::mpsc, thread, time::Duration};

use lookback_capture::{CaptureOptions, CaptureSession, Gpu, find_window};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::CreateSolidBrush,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const RED: u8 = 200;
const GREEN: u8 = 40;
const BLUE: u8 = 90;

extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: passes on exactly what Windows gave us.
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

/// Shows the window on its own thread, because a window needs a message loop.
/// The thread ends together with the test program.
fn open_test_window() {
    let (ready, opened) = mpsc::channel();
    thread::spawn(move || {
        // SAFETY: standard window setup. All strings are static, and the class
        // and brush live as long as the program.
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(None).unwrap().into(),
                lpszClassName: w!("LookbackTestWindow"),
                hbrBackground: CreateSolidBrush(COLORREF(u32::from_le_bytes([
                    RED, GREEN, BLUE, 0,
                ]))),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            CreateWindowExW(
                WS_EX_TOPMOST,
                class.lpszClassName,
                w!("Lookback capture test"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                50,
                50,
                400,
                300,
                None,
                None,
                Some(class.hInstance),
                None,
            )
            .unwrap();
            ready.send(()).unwrap();

            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        }
    });
    opened.recv().unwrap();
}

#[test]
fn captured_window_has_the_right_colour() {
    open_test_window();
    let window = find_window("LOOKBACK capture test").unwrap();
    let gpu = Gpu::new().unwrap();
    let options = CaptureOptions { cursor: false };
    let mut session = CaptureSession::start(&gpu, &window, options).unwrap();

    let image = session
        .next_frame(Duration::from_secs(10))
        .unwrap()
        .to_image()
        .unwrap();

    // Windows adds invisible resize borders, so only check the rough size.
    assert!((300..=400).contains(&image.width()), "{}", image.width());
    assert!((200..=300).contains(&image.height()), "{}", image.height());
    let centre = image.pixel(image.width() / 2, image.height() / 2);
    assert_eq!(centre, Some([RED, GREEN, BLUE]));

    let path = std::env::temp_dir().join("lookback-capture-test.png");
    image.save_png(&path).unwrap();
    assert!(path.metadata().unwrap().len() > 0);
}
