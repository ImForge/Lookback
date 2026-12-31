//! Recognises running games.
//!
//! A game is recognised by the name of its program file. Lookback only reads
//! the public list of running programs. It never opens a game's process,
//! which is what anti-cheat software watches for.

mod games;
#[cfg(windows)]
mod win;

pub use games::{Error, Games};
#[cfg(windows)]
pub use win::find_running;
