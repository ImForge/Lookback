# Lookback

A lightweight, open source game clipper for Windows 10 and 11, written in Rust.

Lookback will keep the last few seconds of your game in memory and save them as an MP4 when you press a hotkey. There is no account, no cloud and no upload.

**Status:** early development. Right now it can list your open windows and save a frame of one as a PNG.

## Try it

You need [Rust](https://rustup.rs) on Windows, including the Visual Studio C++ Build Tools that its installer offers.

```powershell
# See which windows can be captured
cargo run -p lookback -- windows

# Save one frame of a window, using any part of its title
cargo run -p lookback -- snapshot "notepad" -o notepad.png
```

A minimized window cannot be captured, because Windows does not draw it.

## Anti-cheat

Lookback only uses Windows Graphics Capture, the official Windows screen capture API. It never injects code into a game or hooks its graphics calls.

## How the code is organised

| Folder | What it does |
| --- | --- |
| `crates/capture` | Finds windows and grabs their frames from the graphics card |
| `crates/app` | The `lookback` program |

## Working on it

These are the same checks that run on GitHub for every push:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

On Windows, the tests open a small coloured window for a moment and capture it. On Linux, only the portable parts are built and tested.

## Licence

[MIT](LICENSE)
