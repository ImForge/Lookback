use std::collections::HashMap;

use crate::win::{Program, running_programs};

/// The program files of voice chat apps.
const APPS: [&str; 12] = [
    "Discord.exe",
    "DiscordPTB.exe",
    "DiscordCanary.exe",
    "Vesktop.exe",
    "ts3client_win64.exe",
    "TeamSpeak.exe",
    "mumble.exe",
    "Element.exe",
    "Telegram.exe",
    "ms-teams.exe",
    "Zoom.exe",
    "Skype.exe",
];

/// Finds a running voice chat app, and returns the id of its main process.
pub fn voice_chat() -> Option<u32> {
    let programs = running_programs()
        .inspect_err(|error| tracing::warn!(%error, "could not list programs"))
        .ok()?;
    main_process(&programs, &APPS)
}

/// These apps start themselves several times. The main process is the one that
/// started the others. If several apps are open, the first in the list counts.
fn main_process(programs: &HashMap<u32, Program>, apps: &[&str]) -> Option<u32> {
    apps.iter().find_map(|app| {
        let is_app = |program: &Program| program.exe.eq_ignore_ascii_case(app);
        programs
            .iter()
            .filter(|(_, program)| is_app(program))
            .filter(|(_, program)| !programs.get(&program.parent).is_some_and(is_app))
            .map(|(&id, _)| id)
            .min()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_process_that_started_the_others() {
        let programs = [
            (4, "explorer.exe", 1),
            (30, "Discord.exe", 50),
            (50, "discord.exe", 4),
            (60, "Discord.exe", 50),
            (20, "mumble.exe", 4),
        ]
        .map(|(id, exe, parent)| {
            let exe = exe.to_owned();
            (id, Program { exe, parent })
        });
        let programs = HashMap::from(programs);
        assert_eq!(main_process(&programs, &APPS), Some(50));
        assert_eq!(main_process(&programs, &["TeamSpeak.exe"]), None);
    }
}
