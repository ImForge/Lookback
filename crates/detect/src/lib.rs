//! Recognises running games and voice chat apps.
//!
//! A game is recognised by the name of its program file. Lookback only reads
//! the public list of running programs. It never opens a game's process,
//! which is what anti-cheat software watches for.

#[cfg(windows)]
mod chat;
mod games;
#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use chat::voice_chat;
pub use games::{Error, Games};
#[cfg(windows)]
pub use win::{find_running, open_programs};
