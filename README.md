# Lookback

A lightweight, open source game clipper for Windows 10 and 11, written in Rust.

Lookback keeps the last few seconds of your game in memory and saves them as an MP4 when you press a hotkey. Clips stay on your PC, unless you choose to send them to your own Google Drive or OneDrive.

![The Lookback window with example clips](docs/clips.png)

- **Light:** about 0.5% of the processor and 57 MB of memory in a test that recorded a small window at 60 frames per second and kept the last 10 seconds. [All numbers, and what they leave out](BENCHMARKS.md).
- **Private:** no Lookback account and no server of ours. Clips are normal MP4 files on your own disk, and nothing leaves your PC unless you turn that on. [Privacy](PRIVACY.md).
- **Automatic:** it notices when a known game opens, and stops when it closes.
- **Safe for your clips:** it never deletes anything unless you allow it.
- **Complete:** cut clips without quality loss, make smaller copies for Discord, record whole sessions, and keep voice chat on its own track.

## Get it

1. Download `lookback.exe` from the [newest release](https://github.com/ImForge/Lookback/releases/latest). You can also [build it yourself](#build-it-yourself).
2. Start it. There is nothing to install. Windows may warn about a program that it does not know yet: click "More info" and then "Run anyway".
3. Play a game, and press **Ctrl+Shift+F10** when something great happens.

The last 30 seconds are now in `Videos\Lookback`, and on the Clips page of the window.

**Tested on** Windows 11 with AMD graphics. Windows 10, HDR screens, and recording with NVIDIA or Intel graphics should work, but nobody has tried them yet. [Tell us how it went](https://github.com/ImForge/Lookback/issues/new/choose) if you do.

## Using it

The icon is grey while Lookback waits for a game, and red while it records one. Ctrl+Shift+F10 then saves the last 30 seconds. Click the icon to open the window with your clips and settings, or right-click it for a menu that saves a clip with the mouse.

Windows may put the icon behind the small arrow next to the clock. Starting Lookback again also opens the window. Closing the window does not stop recording; "Quit Lookback" in the menu does.

Clips have the PC's sound and your microphone. The window shows whether the microphone is recorded, and a click there leads to the switch that turns it off. The first sound track has both together, because most players only play that one. Both also get a track of their own, which you can use in a video editor instead.

The Sound page lets you choose the microphone, and shows with a moving bar whether it hears you. If you hold a key to talk in your games, choose "Record it only while I hold my talk key" and pick the same key there. Lookback only looks whether the key is down, so it keeps working in the game.

"Keep voice chat apart" on the Sound page adds two more tracks: one with only voice chat, such as Discord, and one with everything except that. The first track still has all of it, so clips sound right everywhere.

Clips go to `Videos\Lookback`, in a folder for each game. `lookback record --help` lists options for a single run.

## Games

Recording starts when a known game opens and stops when it closes. You can still save the last moments for a minute after that.

The built-in list is [`crates/detect/games.toml`](crates/detect/games.toml). Adding a game there is an easy first contribution. To add one just for yourself, start the game, open the page "Games and screens" and choose "Add".

On the same page you can record a whole screen instead, all the time and whatever is on it. That also helps with a game that gives a black picture.

A game can also have its own quality, clip lengths and keys, on the same page.

## Settings and storage

Lookback starts with Windows and waits next to the clock. You can turn that off on the General page of its window.

![The page for quality and memory](docs/video-and-memory.png)

The window also changes clip lengths, hotkeys, quality, memory, sound, storage and notifications. You can have several clip lengths, each with its own hotkey. Changes work right away.

Everything is stored in a text file with explanations, which you can also edit yourself. `lookback files` prints where it is.

All clips together may use 5 GB by default. When a clip does not fit, Lookback refuses to save it and tells you. It never deletes anything unless you turn that on in the settings. Then it deletes your oldest clips to make room, but never:

- favorites, which you mark with the star below a clip, or in the menu of the tray icon
- videos in the folder that Lookback did not make

`lookback clips` lists your clips and the space they use. Each clip has a small `.json` file next to it with its details. Keep the two together.

## Clips in Google Drive or OneDrive

New clips stay on your PC by default. On the Storage page, "Where new clips go" can send them to your own Google Drive or OneDrive instead:

1. Choose Google Drive or OneDrive.
2. Click the button to sign in. Your browser opens, and you sign in on the page of Google or Microsoft. Lookback never sees your password.

From then on, each new clip is uploaded right after you save it, into a folder for each game: `Lookback` in Google Drive, or `Apps\Lookback` in OneDrive. This includes whole sessions, which can be many gigabytes.

- **A clip is on your PC until its upload is complete.** Lookback then compares the copy in the cloud with the one here, and only deletes the one here if they are the same. Without internet, or with a full drive, clips stay and Lookback tries again. This also works after a restart.
- **Clips you already have stay where they are.** So do the smaller copies that "Share" makes.
- **Uploads use your internet connection.** If a game gets slow after you save a clip, turn on "Upload only when no game is open".
- **Changed your mind about one clip?** While it waits, choose "Keep on this PC" in the menu below it.
- **Lookback can only see its own files there**, not the rest of your drive. "Sign out" forgets the account on this PC. To take the permission back everywhere, use the page for connected apps of your [Google](https://myaccount.google.com/connections) or [Microsoft](https://account.live.com/consent/Manage) account.

OneDrive needs a personal account, not one from work or school. If the choices say "Not in this copy", the program was built without them: [docs/cloud-setup.md](docs/cloud-setup.md) explains how to add them.

## Moments that are not over yet

On the Shortcuts page, Lookback can keep recording for a few seconds after you press the keys. Clips do not get longer: with 5 seconds, a clip of 30 has 25 seconds from before the keys and 5 from after.

The same page has keys that turn the microphone in your clips off and on. Its volume and your talk keys are on the Sound page.

Every change saves itself, and "Undo" takes the last one back.

## Whole sessions

Lookback can also write everything to the disk, from when you start it until you stop it or close the game. Start it in the menu of the icon, or choose keys on the Shortcuts page. The same page can do this for every game by itself. Clips still work meanwhile.

If the PC crashes, you lose at most the last few seconds: Lookback repairs the file when it starts again.

## Cutting clips

Choose "Cut" in the menu below a clip to keep only the best part. The two pictures show the first and last moment that stay. Save them as a new clip, or replace the original, which then goes to the Recycle Bin. Nothing is compressed again, so this takes a moment and loses no quality.

## Sharing clips

Chat apps refuse large files. Choose "Share" in the same menu to make a copy that fits in 10 MB, or any other size. It has the first sound track, with everything in it. Lookback does not send it anywhere: it shows you the file, and you send it wherever you like.

## Control from other programs

A Stream Deck, a script or any other program can tell the running Lookback what to do:

```powershell
lookback clip       # Save a clip with the first length in the settings
lookback clip 30    # Save the last 30 seconds
lookback session    # Start to record everything, or stop it
lookback status     # Show what Lookback is doing
```

Commands print into the window you typed them in, but PowerShell does not wait for them when you start `lookback.exe` yourself. Add `| Out-Host` to make it wait, as in `lookback clips | Out-Host`.

On a Stream Deck, use the action that opens a program, with the full path of `lookback.exe` followed by one of these words.

## New versions

The General page can look for a newer version, and open the page to download it. This asks GitHub, and only when you click the button, or each time the window opens if you turn that on. Apart from this, Lookback only uses the internet to upload clips, if you turned that on.

## Portable copy

Put an empty file with the name `config.toml` next to `lookback.exe`. That copy then keeps its settings, list of games and logs in the same folder, for example on a USB drive, and does not start with Windows.

## HDR screens

If HDR is on in Windows, clips still get normal colours, so they look right in every player and chat app. Very bright parts, such as the sun, keep their detail instead of turning into a white spot.

## Limits

A minimized window cannot be captured, because Windows does not draw it. Lookback leaves that time out, so a clip goes straight from before to after.

Some games in full screen draw past the part of Windows that gives pictures of windows. Lookback then copies the screen instead, but only while the game is in front and fills it. If neither works, it tells you, and borderless mode in the game's settings helps. The mouse pointer is not in pictures that come from the screen.

Windows can hide notifications while you play in full screen. The short sound still tells you: two rising notes when a clip is saved, two falling notes when something is wrong.

If something does not work, "Open log folder" in the menu shows files that explain what happened. They are only on your PC.

## Anti-cheat

Lookback only uses Windows Graphics Capture, the official Windows screen capture API. It never injects code into a game, hooks its graphics calls or opens its process. Games are recognised by their file name in the public list of running programs.

## How the code is organised

| Folder | What it does |
| --- | --- |
| `crates/capture` | Finds windows and screens, and grabs their frames from the graphics card |
| `crates/detect` | Recognises running games and voice chat apps |
| `crates/audio` | Records PC sound, single programs and the microphone as steady streams |
| `crates/encode` | Compresses frames to H.264 with the graphics card, or in software without one, and sound to AAC |
| `crates/buffer` | Keeps the last seconds of compressed video and sound in memory |
| `crates/mux` | Writes compressed video and sound into an MP4 file, and cuts such files |
| `crates/recorder` | Joins the parts above and saves clips |
| `crates/storage` | Applies the storage limit and keeps track of saved clips |
| `crates/cloud` | Signs in to Google Drive and OneDrive, and uploads clips |
| `crates/config` | Reads and writes the settings file |
| `crates/ui` | The window with clips and settings |
| `crates/app` | The `lookback` program: tray icon, hotkeys, notifications and commands |

## Build it yourself

You need [Rust](https://rustup.rs) on Windows, including the Visual Studio C++ Build Tools that its installer offers.

```powershell
# Start Lookback and open its window
cargo run --release -p lookback

# See which windows can be captured
cargo run -p lookback -- windows

# Save one frame of a window, using any part of its title
cargo run -p lookback -- snapshot "notepad" -o notepad.png

# Record any other window
cargo run --release -p lookback -- record "notepad"
```

## Working on it

[CONTRIBUTING.md](CONTRIBUTING.md) explains how the parts fit together and how to add a game. [ROADMAP.md](ROADMAP.md) lists what is planned.

These are the same checks that run on GitHub for every push:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

On Windows, the tests open a small coloured window, record it and check the saved clip. On Linux, only the portable parts are built and tested.

## Licence

[MIT](LICENSE)
