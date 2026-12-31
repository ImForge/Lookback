//! Pictures of a game that fills the whole screen.
//!
//! Such a game can draw straight to the screen, past the part of Windows that
//! puts windows together. Capture of its window then stands still. Windows'
//! other way to get pictures, Desktop Duplication, copies what the screen
//! shows, and that also works for these games. It is only used while the game
//! is in front and covers the screen, so nothing else gets into a clip.

use std::time::{Duration, Instant};

use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Gdi::{
                GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
            },
        },
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect},
    },
    core::Interface,
};

use super::{Gpu, hdr::InUse};
use crate::Result;

/// How long the window must stand still before the screen is used.
const STILL_AFTER: Duration = Duration::from_millis(500);

/// The window works again when this many of its pictures arrive in a second.
const PICTURES_WHEN_MOVING: u32 = 20;

/// After a failure, such as while the game changes the screen's resolution.
const RETRY_EVERY: Duration = Duration::from_millis(500);

/// A copy, its size, and what keeps it from being drawn over.
pub type Picture = (ID3D11Texture2D, (u32, u32), InUse);

/// Decides when pictures must come from the screen, and gets them.
pub struct FullScreen {
    window: HWND,
    /// When the window last gave a picture.
    moved_at: Instant,
    /// Counts the window's pictures since a moment.
    pictures: (Instant, u32),
    screen: Option<ScreenCopy>,
    try_at: Instant,
    failed: bool,
}

impl FullScreen {
    pub fn new(window: HWND) -> Self {
        let now = Instant::now();
        Self {
            window,
            moved_at: now,
            pictures: (now, 0),
            screen: None,
            try_at: now,
            failed: false,
        }
    }

    /// Whether pictures come from the screen now, and not from the window.
    pub fn is_active(&self) -> bool {
        self.screen.is_some()
    }

    /// Whether they should, but Windows does not allow it.
    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// Call this for every frame, with whether the window gave a new picture.
    pub fn follow(&mut self, gpu: &Gpu, window_moved: bool) {
        let now = Instant::now();
        if window_moved {
            self.moved_at = now;
            self.pictures.1 += 1;
        }
        let mut window_works = false;
        if now - self.pictures.0 >= Duration::from_secs(1) {
            window_works = self.pictures.1 >= PICTURES_WHEN_MOVING;
            self.pictures = (now, 0);
        }

        if self.screen.is_some() {
            if window_works || filled_screen(self.window).is_none() {
                self.stop();
            }
            return;
        }
        if now - self.moved_at < STILL_AFTER {
            self.failed = false;
            return;
        }
        if now < self.try_at {
            return;
        }
        self.try_at = now + RETRY_EVERY;
        let Some(monitor) = filled_screen(self.window) else {
            self.failed = false;
            return;
        };
        self.screen = ScreenCopy::start(gpu, monitor).ok();
        self.failed = self.screen.is_none();
    }

    /// The screen's newest picture, if it changed since the last call.
    pub fn picture(&mut self) -> Option<Picture> {
        let picture = match self.screen.as_mut()?.picture() {
            Ok(picture) => picture?,
            Err(_) => {
                // Normal when the resolution changes. The next try is soon.
                self.stop();
                return None;
            }
        };
        // The person may have just left the game. Their desktop is not for clips.
        if filled_screen(self.window).is_none() {
            self.stop();
            return None;
        }
        Some(picture)
    }

    fn stop(&mut self) {
        self.screen = None;
        self.try_at = Instant::now() + RETRY_EVERY;
    }
}

/// The screen that `window` covers completely while it is in front.
fn filled_screen(window: HWND) -> Option<HMONITOR> {
    let mut area = RECT::default();
    let mut about = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: these accept any handle, and the output pointers are valid.
    let monitor = unsafe {
        if GetForegroundWindow() != window {
            return None;
        }
        GetWindowRect(window, &mut area).ok()?;
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONULL);
        if !GetMonitorInfoW(monitor, &mut about).as_bool() {
            return None;
        }
        monitor
    };
    let screen = about.rcMonitor;
    let covered = area.left <= screen.left
        && area.top <= screen.top
        && area.right >= screen.right
        && area.bottom >= screen.bottom;
    covered.then_some(monitor)
}

/// Copies what one screen shows.
struct ScreenCopy {
    gpu: Gpu,
    source: IDXGIOutputDuplication,
    copies: Vec<Copy>,
}

struct Copy {
    texture: ID3D11Texture2D,
    about: D3D11_TEXTURE2D_DESC,
    in_use: InUse,
}

impl ScreenCopy {
    fn start(gpu: &Gpu, monitor: HMONITOR) -> Result<Self> {
        let device: IDXGIDevice = gpu.device().cast()?;
        // SAFETY: plain calls on valid objects. Listing ends with an error.
        unsafe {
            let adapter = device.GetAdapter()?;
            let mut number = 0;
            // A screen on another graphics card is not found.
            let output = loop {
                let output = adapter.EnumOutputs(number)?;
                if output.GetDesc()?.Monitor == monitor {
                    break output;
                }
                number += 1;
            };
            let source = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
            let rotation = source.GetDesc().Rotation;
            if ![DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_MODE_ROTATION_IDENTITY].contains(&rotation) {
                // Its pictures would lie on their side.
                return Err(windows::core::Error::from(DXGI_ERROR_UNSUPPORTED).into());
            }
            Ok(Self {
                gpu: gpu.clone(),
                source,
                copies: Vec::new(),
            })
        }
    }

    fn picture(&mut self) -> Result<Option<Picture>> {
        let mut about = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut picture = None;
        // SAFETY: the output pointers are valid.
        match unsafe { self.source.AcquireNextFrame(0, &mut about, &mut picture) } {
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            other => other?,
        }
        // Zero means that only the mouse moved.
        let copied = match picture {
            Some(picture) if about.LastPresentTime != 0 => self.copy(&picture).map(Some),
            _ => Ok(None),
        };
        // SAFETY: there is a frame, and nothing uses it after the copy.
        unsafe { self.source.ReleaseFrame()? };
        copied
    }

    /// Windows wants its picture back before it gives the next one.
    fn copy(&mut self, picture: &IDXGIResource) -> Result<Picture> {
        let picture: ID3D11Texture2D = picture.cast()?;
        let mut about = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: the output pointer is valid.
        unsafe { picture.GetDesc(&mut about) };
        self.copies.retain(|copy| {
            (copy.about.Width, copy.about.Height, copy.about.Format)
                == (about.Width, about.Height, about.Format)
        });
        let free = |copy: &Copy| InUse::strong_count(&copy.in_use) == 1;
        let index = match self.copies.iter().position(free) {
            Some(index) => index,
            None => {
                self.copies.push(self.new_copy(about)?);
                self.copies.len() - 1
            }
        };
        let copy = &self.copies[index];
        // SAFETY: both belong to the same device and have the same size.
        unsafe { self.gpu.context().CopyResource(&copy.texture, &picture) };
        let size = (about.Width, about.Height);
        Ok((copy.texture.clone(), size, copy.in_use.clone()))
    }

    fn new_copy(&self, about: D3D11_TEXTURE2D_DESC) -> Result<Copy> {
        let wanted = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_DEFAULT,
            // What the video processor needs to read it.
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            ..about
        };
        let mut texture = None;
        // SAFETY: the pointers are to live values.
        unsafe {
            self.gpu
                .device()
                .CreateTexture2D(&wanted, None, Some(&mut texture))?;
        }
        Ok(Copy {
            texture: texture.expect("set when the call succeeds"),
            about,
            in_use: InUse::default(),
        })
    }
}
