//! Decides whether a clip may be saved, and keeps track of saved clips.
//!
//! Two rules matter most here. Nothing is deleted unless the person turned
//! that on, and Lookback only ever deletes clips that it made itself.

mod library;
mod rules;

pub use library::{Clip, Details, Library, LongClip};
pub use rules::{Plan, Refusal, Rules, Stored, decide, size_text};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),

    #[error("could not use the clips folder: {0}")]
    Io(#[from] std::io::Error),

    /// The clip itself could not be written.
    #[error("{0}")]
    Write(Box<dyn std::error::Error + Send + Sync>),
}

pub type Result<T> = std::result::Result<T, Error>;
