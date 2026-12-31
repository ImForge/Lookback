//! Opens the settings window with example values and saves nothing:
//! `cargo run -p lookback-ui --example settings`

use lookback_config::Config;
use lookback_ui::{Settings, show};

fn main() -> Result<(), String> {
    let path = std::env::temp_dir().join("lookback-example/config.toml");
    let config = Config::load(&path).map_err(|error| error.to_string())?;
    let folder = "C:\\Users\\you\\Videos\\Lookback".into();
    let settings = Settings::new(config, false, folder, 4_200_000_000, |_, _| Ok(()));
    show(settings, vec![255; 16 * 16 * 4], 16)
}
