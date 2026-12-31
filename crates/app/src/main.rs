#[cfg(windows)]
mod cli;
#[cfg(windows)]
mod library;
#[cfg(windows)]
mod record;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod watch;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    cli::run()
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("Lookback only runs on Windows 10 and 11 for now")
}
