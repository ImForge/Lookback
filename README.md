# Lookback

A lightweight, open source game clipper for Windows 10 and 11, written in Rust.

Lookback will keep the last few seconds of your game in memory and save them as an MP4 when you press a hotkey. There is no account, no cloud and no upload.

**Status:** early development. It recognises many games, records them into memory and saves the last seconds with a hotkey. There is no tray icon or settings window yet.

## Try it

You need [Rust](https://rustup.rs) on Windows, including the Visual Studio C++ Build Tools that its installer offers.

```powershell
# Wait for a game and record it. Ctrl+Shift+F10 saves the last 30 seconds
cargo run --release -p lookback

# See which windows can be captured
cargo run -p lookback -- windows

# Save one frame of a window, using any part of its title
cargo run -p lookback -- snapshot "notepad" -o notepad.png

# Record any other window
cargo run --release -p lookback -- record "notepad"
```

Clips have the PC's sound. Add `--mic` to record your microphone too, as a second sound track that you can mix or mute in an editor. Most players only play the first track.

Clips go to `Videos\Lookback`, in a folder for each game. `lookback record --help` lists options for a single run.

## Games

Recording starts when a known game opens and stops when it closes. You can still save the last moments for a minute after that.

The built-in list is [`crates/detect/games.toml`](crates/detect/games.toml). Adding a game there is an easy first contribution. To add one just for yourself, use your own list; `lookback settings` shows where it is.

## Settings and storage

`lookback settings` shows where the settings file is. It explains each setting, such as clip length, quality, hotkey and folder.

All clips together may use 5 GB by default. When a clip does not fit, Lookback refuses to save it and tells you. It never deletes anything unless you set `overwrite_oldest = true`. Then it deletes your oldest clips to make room, but never:

- favorites, which you mark with `lookback favorite` right after saving a clip
- videos in the folder that Lookback did not make

`lookback clips` lists your clips and the space they use. Each clip has a small `.json` file next to it with its details. Keep the two together.

A minimized window cannot be captured, because Windows does not draw it. For games, use borderless windowed mode; exclusive fullscreen may give a black picture.

## Anti-cheat

Lookback only uses Windows Graphics Capture, the official Windows screen capture API. It never injects code into a game, hooks its graphics calls or opens its process. Games are recognised by their file name in the public list of running programs.

## How the code is organised

| Folder | What it does |
| --- | --- |
| `crates/capture` | Finds windows and grabs their frames from the graphics card |
| `crates/detect` | Recognises running games |
| `crates/audio` | Records PC sound and the microphone as one steady stream |
| `crates/encode` | Compresses frames to H.264 with the graphics card, or in software without one, and sound to AAC |
| `crates/buffer` | Keeps the last seconds of compressed video and sound in memory |
| `crates/mux` | Writes compressed video and sound into an MP4 file |
| `crates/recorder` | Joins the parts above and saves clips |
| `crates/storage` | Applies the storage limit and keeps track of saved clips |
| `crates/config` | Reads the settings file |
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
