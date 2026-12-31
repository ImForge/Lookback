//! Starts Lookback the way a person does, with settings of its own.
#![cfg(windows)]

use std::{
    fs,
    path::Path,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

/// Stops Lookback, also when the test fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Quiet, so that a test never makes a sound, covers someone's screen or
/// records their voice.
fn settings(keys: &str) -> String {
    format!(
        "[clip]\nlengths = [{{ seconds = 5, hotkey = '{keys}' }}]\n\
         [audio]\npc_sound = false\nmicrophone = false\n\
         [notifications]\nshow = false\nsound = false\n"
    )
}

fn wait_for(running: &mut Running, logs: &Path, text: &str) {
    let asked = Instant::now();
    loop {
        let log: String = fs::read_dir(logs)
            .into_iter()
            .flatten()
            .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
            .collect();
        if log.contains(text) {
            return;
        }
        let ended = running.0.try_wait().unwrap();
        assert!(ended.is_none(), "Lookback ended with {ended:?}:\n{log}");
        assert!(
            asked.elapsed() < Duration::from_secs(20),
            "no \"{text}\" in the log:\n{log}"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn runs_in_the_tray_and_follows_the_settings_file() {
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config.toml");
    let clips = folder.path().join("clips");
    let storage = format!("[storage]\nfolder = '{}'\n", clips.display());
    fs::write(&config, settings("Ctrl+Alt+Shift+F22") + &storage).unwrap();

    let program = Command::new(env!("CARGO_BIN_EXE_lookback"))
        .arg("--config")
        .arg(&config)
        .arg("--background")
        .spawn()
        .unwrap();
    let mut running = Running(program);
    let logs = folder.path().join("logs");
    wait_for(&mut running, &logs, "waiting for a game");
    assert!(clips.is_dir());

    let ask = |wish: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lookback"));
        let done = command.arg("--config").arg(&config).args(wish).output();
        let done = done.unwrap();
        let text = String::from_utf8([done.stdout, done.stderr].concat()).unwrap();
        (done.status.success(), text)
    };
    assert_eq!(ask(&["status"]), (true, "Waiting for a game\n".to_owned()));
    let (saved, text) = ask(&["clip", "3"]);
    assert!(
        !saved && text.contains("No game is being recorded"),
        "{text}"
    );
    let (saved, text) = ask(&["clip", "99"]);
    assert!(!saved && text.contains("Only the last 5 seconds"), "{text}");

    fs::write(&config, "[clip]\nlengths = []\n").unwrap();
    wait_for(&mut running, &logs, "The new settings do not work");

    fs::write(&config, settings("Ctrl+Alt+Shift+F23") + &storage).unwrap();
    wait_for(&mut running, &logs, "using new settings");
}
