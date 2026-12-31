use std::collections::HashMap;

use lookback_capture::{WindowInfo, list_windows};
use windows::{
    Win32::{Foundation::CloseHandle, System::Diagnostics::ToolHelp::*},
    core::Result,
};

use crate::Games;

/// Finds the frontmost open window that belongs to a known game, and returns
/// it with the game's name.
pub fn find_running(games: &Games) -> lookback_capture::Result<Option<(String, WindowInfo)>> {
    let programs = running_programs()?;
    let found = list_windows()?.into_iter().find_map(|window| {
        let exe = &programs.get(&window.process_id)?.exe;
        let name = games.recognise(exe, &window.title)?.to_owned();
        Some((name, window))
    });
    Ok(found)
}

/// Open windows that belong to no known game, for the person to choose from: a
/// title and the name of the program file. Each program is there once.
pub fn open_programs(games: &Games) -> lookback_capture::Result<Vec<(String, String)>> {
    // Parts of Windows itself.
    const NEVER_GAMES: [&str; 4] = [
        "explorer.exe",
        "ApplicationFrameHost.exe",
        "TextInputHost.exe",
        "SystemSettings.exe",
    ];
    let programs = running_programs()?;
    let mut found: Vec<(String, String)> = Vec::new();
    for window in list_windows()? {
        let Some(Program { exe, .. }) = programs.get(&window.process_id) else {
            continue;
        };
        let is = |other: &str| other.eq_ignore_ascii_case(exe);
        if window.process_id != std::process::id()
            && games.recognise(exe, &window.title).is_none()
            && !NEVER_GAMES.iter().any(|name| is(name))
            && !found.iter().any(|(_, name)| is(name))
        {
            found.push((window.title, exe.clone()));
        }
    }
    Ok(found)
}

pub struct Program {
    /// The name of its file.
    pub exe: String,
    /// The process that started it.
    pub parent: u32,
}

/// Every running process, by process id.
pub fn running_programs() -> Result<HashMap<u32, Program>> {
    let mut programs = HashMap::new();
    // SAFETY: `entry` has its size filled in, as Windows requires, and the
    // snapshot is closed once.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more.is_ok() {
            let name = &entry.szExeFile;
            let length = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            programs.insert(
                entry.th32ProcessID,
                Program {
                    exe: String::from_utf16_lossy(&name[..length]),
                    parent: entry.th32ParentProcessID,
                },
            );
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot)?;
    }
    Ok(programs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_this_program() {
        let programs = running_programs().unwrap();
        let own = std::env::current_exe().unwrap();
        assert_eq!(
            programs[&std::process::id()].exe.as_str(),
            own.file_name().unwrap().to_str().unwrap()
        );
    }
}
