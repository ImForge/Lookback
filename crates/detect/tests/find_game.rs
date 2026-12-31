//! Puts this test program on the list of games, opens a window, and checks
//! that it is found.
#![cfg(windows)]

#[path = "../../capture/tests/common/mod.rs"]
mod common;

use lookback_detect::{Games, find_running};

#[test]
fn finds_the_window_of_a_listed_game() {
    let program = std::env::current_exe().unwrap();
    let exe = program.file_name().unwrap().to_str().unwrap();
    let list = std::env::temp_dir().join(format!("lookback-{}.toml", std::process::id()));
    std::fs::write(
        &list,
        format!("[[game]]\nname = \"Test game\"\nexe = '{exe}'"),
    )
    .unwrap();
    let games = Games::load(&list).unwrap();
    std::fs::remove_file(&list).unwrap();

    assert_eq!(find_running(&games).unwrap(), None);
    common::open_test_window("Lookback detect test");
    let (name, window) = find_running(&games).unwrap().unwrap();
    assert_eq!(name, "Test game");
    assert_eq!(window.title, "Lookback detect test");
}
