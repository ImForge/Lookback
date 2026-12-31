# Benchmarks

What Lookback costs while it records, and how that was measured.

**Read this first:** these runs recorded small test windows, not games. They show what Lookback itself needs. They do not show what it does to the frame rate of a game, because nobody has measured that yet.

## The PC

All numbers are from one laptop: Windows 11, AMD Ryzen 5 5600H (6 cores, 12 threads) with its built-in AMD Radeon graphics, which did the recording. The laptop also has a GTX 1650, which was not used. Other everyday programs were open.

## Recording

All runs recorded at 60 frames per second and 20 Mbps.

| | 10 minutes | A whole session | Still window |
| --- | --- | --- | --- |
| Video size | 782 x 590 | 1282 x 758 | 1272 x 866 |
| On screen | Black, with a white flash every 2 seconds | Coloured stripes that always move | A text editor |
| Kept in memory | Last 10 seconds | Last 30 seconds, and everything written to the disk | Last 10 seconds |
| Sound | None | PC sound | None |
| Measured for | Nearly 10 minutes | Two times 60 seconds, out of 3 minutes | 45 seconds |
| Processor | 0.50 to 0.52% | 0.65 to 0.66% | 0.44 to 0.80% |
| Private memory | 57 MB | 126 MB | 45 to 60 MB |
| Working set | 69 to 77 MB | 145 to 146 MB | 62 to 77 MB |
| Skipped frames | 0 | 0 | 0 |
| Commit | `ff46f4b` | `ee65347` | `dd0fae1` |

- **Processor** is a part of the whole processor. 0.5% of 12 threads is about 6% of one thread.
- **Private memory** belongs to Lookback alone. The **working set** also counts files of Windows that programs share, so it is higher. Compare a number only with others of the same kind.
- Most of the memory is the video itself: 30 seconds at 20 Mbps are 75 MB. A shorter clip or a lower quality needs less.
- In the 10 minute run, memory did not grow.

The window with clips and settings is a program of its own, and gives its memory back when you close it. Open and idle, it used 138 MB of private memory and 0.04% of the processor.

## Everything else

| What | Result |
| --- | --- |
| Size of the program | 11.3 MB, one file |
| Window opens after a start | 1.6 seconds |
| Window opens again later | 0.7 seconds |
| `lookback status` gets its answer | 77 to 93 ms |
| Session of 3 minutes | 10,815 frames without a gap, 455 MB |
| Recording cut off by force | Repaired in about 0.1 seconds, and about the last 0.7 seconds were lost |

Smaller copies, made on the graphics card at `b79a405`:

| Video | Limit | Copy | Time |
| --- | --- | --- | --- |
| 10 seconds, 25.8 MB | 10 MB | 9.2 MB, 1794 x 1046 at 60 fps | 3.7 s |
| 10 seconds, 26.3 MB | 10 MB | 9.2 MB, 1794 x 1046 at 60 fps | 2.3 s |
| 10 seconds, 25.8 MB | 25 MB | 23.0 MB, 1794 x 1046 at 60 fps | 3.6 s |
| 30 seconds, 76 MB | 10 MB | 9.2 MB, 1234 x 720 at 30 fps | 6.2 s |

## Not measured yet

- The frame rate of a game with and without Lookback
- The load on the graphics card
- A full 1920 x 1080 picture for a long time
- The microphone and voice chat
- NVIDIA and Intel graphics, and Windows 10

Lookback has recorded a real game, with good picture and sound, but without measuring anything.

## Measure it yourself

While Lookback records, its log has a line every 10 seconds with the encoded and skipped frames and the memory of the video. "Open log folder" in the menu of the icon shows the file. For processor and memory, open the Details page of Task Manager and look for `lookback.exe`.

`cargo bench -p lookback-mux` measures how fast a clip is taken out of memory and put together, without a game or a graphics card.

Numbers from other PCs are very welcome. [Open an issue](https://github.com/ImForge/Lookback/issues/new/choose) with your processor, graphics card, video size and what you recorded.
