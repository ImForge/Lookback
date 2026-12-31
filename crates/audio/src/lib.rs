//! Records PC sound and the microphone.
//!
//! Sound arrives from Windows in small pieces with gaps between them: when
//! nothing plays, nothing arrives at all. [`Timeline`] turns those pieces into
//! one stream without holes, so that sound and picture stay lined up.

mod mixer;
#[cfg(windows)]
mod program;
mod timeline;
#[cfg(windows)]
mod win;

pub use mixer::Mixer;
pub use timeline::{BLOCK_FRAMES, Block, CHANNELS, SAMPLE_RATE, Timeline};
#[cfg(windows)]
pub use win::{Capture, Source, microphones, system_time};
