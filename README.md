# Lookback

A lightweight, open source game clipper for Windows 10 and 11, written in Rust.

Lookback will keep the last few seconds of your game in memory and save them as an MP4 when you press a hotkey. There is no account, no cloud and no upload.

**Status:** early development. It can record a window into memory and save the last seconds with a hotkey. There is no game detection or tray icon yet.

## Try it

You need [Rust](https://rustup.rs) on Windows, including the Visual Studio C++ Build Tools that its installer offers.

```powershell
# See which windows can be captured
cargo run -p lookback -- windows

# Save one frame of a window, using any part of its title
cargo run -p lookback -- snapshot "notepad" -o notepad.png

# Record a window, and save the last 30 seconds with Ctrl+Shift+F10
cargo run --release -p lookback -- record "notepad"
```

Clips have the PC's sound. Add `--mic` to record your microphone too, as a second sound track that you can mix or mute in an editor. Most players only play the first track.

Clips go to `Videos\Lookback`. Run `cargo run -p lookback -- record --help` to change the length, quality, hotkey or folder.

A minimized window cannot be captured, because Windows does not draw it. For games, use borderless windowed mode; exclusive fullscreen may give a black picture.

## Anti-cheat

Lookback only uses Windows Graphics Capture, the official Windows screen capture API. It never injects code into a game or hooks its graphics calls.

## How the code is organised

| Folder | What it does |
| --- | --- |
| `crates/capture` | Finds windows and grabs their frames from the graphics card |
| `crates/audio` | Records PC sound and the microphone as one steady stream |
| `crates/encode` | Compresses frames to H.264 with the graphics card, or in software without one, and sound to AAC |
| `crates/buffer` | Keeps the last seconds of compressed video and sound in memory |
| `crates/mux` | Writes compressed video and sound into an MP4 file |
| `crates/recorder` | Joins the parts above and saves clips |
| `crates/app` | The `lookback` program |

## Working on it

These are the same checks that run on GitHub for every push:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

On Windows, the tests open a small coloured window, record it and check the saved clip. On Linux, only the portable parts are built and tested.

## Licence

[MIT](LICENSE)
