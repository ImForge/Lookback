use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
    },
    core::BOOL,
};

use crate::{Error, Result};

/// A monitor that can be captured as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// The number Windows uses to identify the monitor (its HMONITOR).
    pub handle: isize,
    pub width: u32,
    pub height: u32,
}

/// Lists the monitors: the main one first, and then from left to right.
pub fn list_screens() -> Result<Vec<Screen>> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: `add` turns the pointer back into the same Vec, and Windows is
    // done with it before `handles` is used again.
    let listed = unsafe {
        let list = LPARAM(&raw mut handles as isize);
        EnumDisplayMonitors(None, None, Some(add), list)
    };
    if !listed.as_bool() {
        return Err(Error::Windows(windows::core::Error::from_thread()));
    }
    let mut screens: Vec<_> = handles.into_iter().filter_map(describe).collect();
    screens.sort_by_key(|(order, _)| *order);
    Ok(screens.into_iter().map(|(_, screen)| screen).collect())
}

/// Windows calls this once per monitor. Returning true means "keep going".
extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the Vec that `list_screens` passed in, and nothing else
    // uses it at the same time.
    let handles = unsafe { &mut *(list.0 as *mut Vec<HMONITOR>) };
    handles.push(monitor);
    true.into()
}

/// The screen, after something to sort by.
fn describe(monitor: HMONITOR) -> Option<((bool, i32, i32), Screen)> {
    let mut about = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the size is filled in, and Windows checks the handle.
    if !unsafe { GetMonitorInfoW(monitor, &mut about) }.as_bool() {
        return None;
    }
    let area = about.rcMonitor;
    let is_main = about.dwFlags & MONITORINFOF_PRIMARY != 0;
    Some((
        (!is_main, area.left, area.top),
        Screen {
            handle: monitor.0 as isize,
            width: (area.right - area.left).max(0) as u32,
            height: (area.bottom - area.top).max(0) as u32,
        },
    ))
}
