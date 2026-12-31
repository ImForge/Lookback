use std::time::Duration;

pub type Result<T> = std::result::Result<T, Error>;

/// Everything that can go wrong while capturing.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this version of Windows does not support Windows Graphics Capture")]
    Unsupported,

    #[error("no open window has a title containing \"{0}\"")]
    WindowNotFound(String),

    #[error("the window sent no frame within {0:?}; it may be minimized")]
    NoFrame(Duration),

    #[error("a {width}x{height} image with {row_pitch} bytes per row does not fit in {len} bytes")]
    BadImageLayout {
        width: u32,
        height: u32,
        row_pitch: usize,
        len: usize,
    },

    #[error("could not write the PNG: {0}")]
    Png(#[from] png::EncodingError),

    #[error("could not write the file: {0}")]
    Io(#[from] std::io::Error),

    #[cfg(windows)]
    #[error("Windows reported an error: {0}")]
    Windows(#[from] windows::core::Error),
}
