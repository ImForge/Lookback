//! HDR screens, which show brighter light than normal video can hold.
//!
//! Windows can convert such pictures itself, but it cuts off everything that is
//! brighter than white. So ask for the full range, and squeeze it in with a
//! small program on the graphics card.

mod display;
mod tone_mapper;

pub use display::DisplayWatch;
pub use tone_mapper::{InUse, ToneMapper};
