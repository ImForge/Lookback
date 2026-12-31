//! A real window for tests to capture.

use std::{sync::mpsc, thread};

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::CreateSolidBrush,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{HSTRING, w},
};

/// Red, green, blue.
pub const COLOUR: [u8; 3] = [200, 40, 90];

extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: passes on exactly what Windows gave us.
    unsafe { DefWindowProcW(hwnd, message, w, l) }
}

/// Opens a 400x300 window with the given title and fills it with [`COLOUR`].
/// It gets its own thread, because a window needs a message loop. The thread
/// ends together with the test program.
pub fn open_test_window(title: &'static str) {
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
                    COLOUR[0], COLOUR[1], COLOUR[2], 0,
                ]))),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            CreateWindowExW(
                WS_EX_TOPMOST,
                class.lpszClassName,
                &HSTRING::from(title),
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
