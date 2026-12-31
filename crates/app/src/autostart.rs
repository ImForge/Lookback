//! Starting with Windows. Programs listed under this registry key start when
//! the person signs in. It needs no administrator rights.

use windows_registry::CURRENT_USER;

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Lookback";

/// Whether this copy of Lookback starts with Windows. An entry for a copy
/// somewhere else does not count.
pub fn is_on() -> bool {
    let entry = CURRENT_USER.open(KEY).and_then(|key| key.get_string(NAME));
    matches!((entry, command()), (Ok(entry), Ok(command)) if entry == command)
}

pub fn set(on: bool) -> anyhow::Result<()> {
    if on == is_on() {
        return Ok(());
    }
    let key = CURRENT_USER.create(KEY)?;
    if on {
        key.set_string(NAME, command()?)?;
    } else {
        key.remove_value(NAME)?;
    }
    Ok(())
}

fn command() -> anyhow::Result<String> {
    // The quotes are needed for folders with spaces in their name.
    Ok(format!("\"{}\"", std::env::current_exe()?.display()))
}
