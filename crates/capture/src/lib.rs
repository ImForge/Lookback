//! Finds windows and screens, and grabs their frames.
//!
//! Capture uses Windows Graphics Capture, the official Windows screen capture
//! API, and Desktop Duplication for games in full screen that it gives no new
//! pictures of. Nothing is injected into the captured program, which is what keeps
//! this approach safe with anti-cheat software.
//!
//! [`Image`] is plain Rust and works everywhere. Everything that talks to
//! Windows lives in the private `win` module and is only built for Windows.

mod error;
mod image;
#[cfg(windows)]
mod win;

pub use error::{Error, Result};
pub use image::Image;
#[cfg(windows)]
pub use win::{
    CaptureOptions, CaptureSession, Gpu, GpuFrame, Screen, Target, WindowInfo, find_window,
    list_screens, list_windows,
};
