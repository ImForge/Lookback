use std::time::{Duration, Instant};

use windows::Win32::{
    Devices::Display::*,
    Foundation::{ERROR_SUCCESS, HWND, LUID},
    Graphics::{
        Dxgi::{CreateDXGIFactory1, IDXGIFactory1},
        Gdi::{
            GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
            MonitorFromWindow,
        },
    },
};

const LOOK_EVERY: Duration = Duration::from_secs(1);

/// Follows whether the captured thing is on an HDR screen. A window can move to
/// another screen, and people can switch HDR on and off.
pub struct DisplayWatch {
    /// `None` for a capture of `monitor` itself.
    window: Option<HWND>,
    monitor: HMONITOR,
    /// Knows when anything about the screens changes. Asking it is cheap, but
    /// asking about the screens is not.
    factory: Option<IDXGIFactory1>,
    look_at: Instant,
    white: Option<f32>,
}

impl DisplayWatch {
    pub fn window(window: HWND) -> Self {
        Self::new(Some(window), monitor_of(window))
    }

    pub fn screen(monitor: HMONITOR) -> Self {
        Self::new(None, monitor)
    }

    fn new(window: Option<HWND>, monitor: HMONITOR) -> Self {
        Self {
            window,
            monitor,
            factory: factory(),
            look_at: Instant::now() + LOOK_EVERY,
            white: hdr_white(monitor),
        }
    }

    /// How bright white is in normal programs, if this is an HDR screen. The
    /// unit is that of HDR pictures: 1 is 80 nits.
    pub fn white(&self) -> Option<f32> {
        self.white
    }

    /// Returns whether [`white`](Self::white) changed.
    pub fn look(&mut self) -> bool {
        let now = Instant::now();
        if now < self.look_at {
            return false;
        }
        self.look_at = now + LOOK_EVERY;
        let monitor = self.window.map_or(self.monitor, monitor_of);
        // SAFETY: plain call on a valid object.
        let current = |factory: &IDXGIFactory1| unsafe { factory.IsCurrent() }.as_bool();
        if monitor == self.monitor && self.factory.as_ref().is_none_or(current) {
            return false;
        }
        self.monitor = monitor;
        self.factory = factory();
        let white = hdr_white(monitor);
        std::mem::replace(&mut self.white, white) != white
    }
}

fn factory() -> Option<IDXGIFactory1> {
    // SAFETY: plain call.
    unsafe { CreateDXGIFactory1() }.ok()
}

fn monitor_of(window: HWND) -> HMONITOR {
    // SAFETY: this accepts any handle, including one that is gone.
    unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }
}

fn hdr_white(monitor: HMONITOR) -> Option<f32> {
    let name = name_of(monitor)?;
    let path = active_paths()?.into_iter().find(|path| {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        let from = &path.sourceInfo;
        source.header = header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            from.adapterId,
            from.id,
        );
        // SAFETY: the header describes the struct that it is the start of.
        let answer = unsafe { DisplayConfigGetDeviceInfo((&raw mut source).cast()) };
        answer == 0 && source.viewGdiDeviceName == name
    })?;
    let screen = &path.targetInfo;

    let mut colour = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            screen.adapterId,
            screen.id,
        ),
        ..Default::default()
    };
    // SAFETY: as above.
    let answer = unsafe { DisplayConfigGetDeviceInfo((&raw mut colour).cast()) };
    // SAFETY: every value is valid for this union of numbers.
    let flags = unsafe { colour.Anonymous.value };
    // The second flag is "on". The third is for normal screens that only have
    // their colours managed.
    if answer != 0 || flags & 0b110 != 0b010 {
        return None;
    }

    let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
        header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            screen.adapterId,
            screen.id,
        ),
        ..Default::default()
    };
    // SAFETY: as above.
    let answer = unsafe { DisplayConfigGetDeviceInfo((&raw mut white).cast()) };
    // Windows counts in thousandths of 80 nits.
    Some(match white.SDRWhiteLevel {
        level if answer == 0 && level > 0 => level as f32 / 1000.0,
        _ => 1.0,
    })
}

fn header<T>(
    r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type,
        size: size_of::<T>() as u32,
        adapterId: adapter,
        id,
    }
}

/// Such as `\\.\DISPLAY1`, followed by zeros.
fn name_of(monitor: HMONITOR) -> Option<[u16; 32]> {
    let mut about = MONITORINFOEXW::default();
    about.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: the size says that there is room for the name too.
    let known = unsafe { GetMonitorInfoW(monitor, (&raw mut about).cast::<MONITORINFO>()) };
    known.as_bool().then_some(about.szDevice)
}

/// Which graphics card outputs go to which screens.
fn active_paths() -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    let (mut paths, mut modes) = (0, 0);
    // SAFETY: both are valid output pointers.
    let sizes =
        unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) };
    if sizes != ERROR_SUCCESS {
        return None;
    }
    let mut path_list = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
    let mut mode_list = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
    // SAFETY: the lists have room for as many items as the numbers say.
    let listed = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path_list.as_mut_ptr(),
            &mut modes,
            mode_list.as_mut_ptr(),
            None,
        )
    };
    path_list.truncate(paths as usize);
    (listed == ERROR_SUCCESS).then_some(path_list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list_screens;

    #[test]
    fn screens_are_found_by_name() {
        for screen in list_screens().unwrap() {
            let monitor = HMONITOR(screen.handle as *mut _);
            assert!(name_of(monitor).unwrap().starts_with(&[u16::from(b'\\')]));
            let mut watch = DisplayWatch::screen(monitor);
            println!("{screen:?}: white is {:?}", watch.white());
            assert!(watch.white().is_none_or(|white| white >= 1.0));
            watch.look_at = Instant::now();
            assert!(!watch.look(), "nothing changed");
        }
    }
}
