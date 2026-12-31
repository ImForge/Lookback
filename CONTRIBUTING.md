# Contributing to Lookback

Thank you for helping. Small pull requests are welcome, and so are bug reports from hardware that we do not have.

## An easy first contribution: add a game

1. Start the game, and find its program file: open Task Manager, right-click the game and choose "Go to details".
2. Add it to [`crates/detect/games.toml`](crates/detect/games.toml). The file explains the format. Keep it sorted by name.
3. Run `cargo test -p lookback-detect`, which checks the list.
4. If you can, record the game with Lookback once, and say in the pull request that it works.

## Building

You need Windows 10 or 11 and [Rust](https://rustup.rs) with the Visual Studio C++ Build Tools that its installer offers.

```powershell
cargo run -p lookback                 # the tray icon
cargo run -p lookback -- --help       # all commands
```

To leave your own settings and clips alone while you work on the code, use a settings file somewhere else. The list of games and the logs then go next to it. Set the folder for clips in that file too.

```powershell
cargo run -p lookback -- --config D:\test\config.toml
```

## How the parts fit together

Each folder in `crates` does one job and knows as little as possible about the others:

```text
detect    a known game is open
  |
capture   its picture, on the graphics card        audio     PC sound, microphone
  |                                                  |
encode    H.264 -----------------------------------  AAC
  |                                                  |
buffer    the last seconds of both, in memory
  |
mux       an MP4 file, when you press the hotkey
  |
storage   is there room for it, and where does it go
```

`recorder` runs the middle part on background threads. `cloud` brings clips to Google Drive or OneDrive. `config` reads and writes the settings file, `ui` draws the window, and `app` ties everything to the tray icon and hotkeys. The start of each `lib.rs` says more.

Three rules hold everywhere:

- **Never touch the game.** No injecting code, no hooking, no opening its process. Anti-cheat software would be right to object.
- **Never lose a clip.** A clip that goes to a cloud is deleted here only after its copy there was checked. New clips are complete before old ones are deleted, and nothing is deleted unless the person asked for it.
- **Nothing leaves the PC unless the person asks.** Clips only go to their own Google Drive or OneDrive, and only after they choose that. No servers of ours and no statistics.

## Testing

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

GitHub runs the same three on Windows and Linux for every pull request.

**Without a graphics card**, such as in a virtual machine, everything still works: Windows draws and encodes in software. The tests open a small coloured window, record it, and decode the clip again.

**Without Windows**, the storage rules, settings, window, buffer, MP4 writer, list of games and sound timing can be built and tested. `cargo run -p lookback-ui --example window` opens the window with example clips. Check the rest with `cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc`.

Tests must never record a microphone, and never use a real account: `crates/cloud/src/tests.rs` has a small server that behaves like Google Drive and OneDrive.

`cargo bench -p lookback-mux` measures the parts that run for every frame and every save. Run it before and after a change to them.

## Code style

- Plain names and short functions. A comment says why, not what.
- Every `unsafe` block has a `SAFETY` comment that says why it is fine. The build fails without one.
- A new dependency needs a reason in the pull request.
