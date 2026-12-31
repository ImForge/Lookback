use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
            IsWindowVisible,
        },
    },
    core::BOOL,
};

use crate::{Error, Result};

/// An open window that can be captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// The number Windows uses to identify the window (its HWND).
    pub handle: isize,
    pub title: String,
    pub process_id: u32,
}

/// Lists the windows a person would recognise as open, front to back.
pub fn list_windows() -> Result<Vec<WindowInfo>> {
    let mut windows: Vec<WindowInfo> = Vec::new();
    // SAFETY: `add_window` turns the pointer back into the same Vec, and
    // EnumWindows finishes before `windows` is used again.
    unsafe { EnumWindows(Some(add_window), LPARAM(&raw mut windows as isize))? };
    Ok(windows)
}

/// Finds the frontmost window whose title contains `title`, ignoring case.
pub fn find_window(title: &str) -> Result<WindowInfo> {
    let wanted = title.to_lowercase();
    list_windows()?
        .into_iter()
        .find(|window| window.title.to_lowercase().contains(&wanted))
        .ok_or_else(|| Error::WindowNotFound(title.to_owned()))
}

/// Windows calls this once per window. Returning true means "keep going".
extern "system" fn add_window(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the Vec that `list_windows` passed in, and nothing
    // else uses it while EnumWindows runs.
    let windows = unsafe { &mut *(list.0 as *mut Vec<WindowInfo>) };
    windows.extend(describe(hwnd));
    true.into()
}

/// `None` for windows that are hidden, minimized or have no title.
fn describe(hwnd: HWND) -> Option<WindowInfo> {
    // SAFETY: these calls accept any handle and fail cleanly on a closed one.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_cloaked(hwnd) {
            return None;
        }
        // One extra place for the terminating zero that Windows writes.
        let mut text = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
        let length = GetWindowTextW(hwnd, &mut text) as usize;
        let title = String::from_utf16_lossy(&text[..length]);
        if title.trim().is_empty() {
            return None;
        }

        let mut process_id = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
        Some(WindowInfo {
            handle: hwnd.0 as isize,
            title,
            process_id,
        })
    }
}

/// Windows keeps some app windows "visible" but cloaked, meaning not drawn.
/// Suspended Store apps and windows on other virtual desktops are like this.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the pointer and size describe `cloaked`.
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };
    result.is_ok() && cloaked != 0
}
