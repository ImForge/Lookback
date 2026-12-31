// Without this, Windows would open a console next to the tray icon. Tests need
// one to report what they found.
#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(windows)]
mod account;
#[cfg(windows)]
mod autostart;
#[cfg(windows)]
mod cli;
#[cfg(windows)]
mod control;
#[cfg(windows)]
mod files;
#[cfg(windows)]
mod frame;
#[cfg(windows)]
mod hotkeys;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod notify;
#[cfg(windows)]
mod record;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod thumbnail;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod upload;
#[cfg(windows)]
mod watch;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    cli::run()
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Lookback only runs on Windows 10 and 11 for now")
}
