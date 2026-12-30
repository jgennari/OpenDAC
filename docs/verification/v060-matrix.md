# v0.6.0 playback and storage matrix

December 29, 2026. [Installed private player da80e99](v060-installed.md) on one HW 1.0.0 Nano, empty jack, one backed-up 127.9 GB SDXC card, macOS and a single USB Control client. Raw reports stayed private. These are digital observations. See [fixture generation](../development/060-fixtures.md) for file formats, exact counts and host validation.

## Signal tools

| 48 kHz run | Credited / expected frames | NTV1 samples in loop | Start command to observed stop |
| --- | ---: | ---: | ---: |
| Noise | 96,000 / 96,000 | 12 | 3.35 s |
| Sweep | 480,000 / 480,000 | 55 | 11.31 s |
| Bench Test, early Back | 130,080 / 1,440,000 | 14 | 4.31 s |
| Bench Test, full restart | 1,440,000 / 1,440,000 | 155 | 31.30 s |

Host intervals include startup, status polling and cleanup. Early Back included a 950 ms wait. All four terminal reports returned phase 4, zero first fault, underflow, cleanup fault and renderer detail, and timed shutdown (NTV1 word 13 bit 31). The [shutdown path](../../board/src/bin/player/native_output.rs) checks the linked mute register before and after headphone power-down. The [player](../../board/src/bin/player/native.rs) publishes the timed flag on successful retirement. This is indirect readback evidence. The host cannot independently measure analog silence. MSP and PSP readings were 112 and 6,464 bytes on each run.

## USB File

With both disks mounted at 480 Mb/s, created a new SD folder containing the 24 fixtures and three random 8 MiB files. Writes included fsync. After ejecting both disks and remounting, all 27 SHA-256 comparisons passed. Both volumes ejected normally again. Each IO01 report showed SD width 4, internal clock 24 MHz and two reset observations. Internal writes stayed at one sector per call.

| Measurement | File 1 | File 2 | File 3 | Median |
| --- | ---: | ---: | ---: | ---: |
| SD write MB/s | 1.351 | 1.882 | 1.854 | 1.854 |
| SD fresh read MB/s | 4.454 | 4.346 | 4.347 | 4.347 |

The [earlier single-card trials](../development/usb-width.md) measured medians of 2.190 MB/s for one-bit reads and 4.018 MB/s for writable four-bit reads. This run reached 1.98 times the historical one-bit rate. Firmware and file placement differ. The current driver automatically selects four bits on this card. No one-bit override was used. The write median remained below the provisional 4 MB/s target.

The write session completed 84,960 SD sectors in 2,990 calls. The fresh read session completed 97,404 SD sectors in 3,463 calls. These counts include filesystem activity. They show multiblock operation, without tracing individual commands on the bus.

## SD playback

With Auto Advance off, all 14 six-second MP3 files (mono and stereo at 8, 11.025, 12, 16, 22.05, 24 and 32 kHz) reached phase 4 with exactly 288,000 output frames at 48 kHz. The first trial compared output credit against source count in error. The complete matrix then used the manifest's output count. All terminal profiles reported zero misses, faults, underflows and cleanup errors. This checks conversion rate and duration. Sample values and channel mapping require separate evidence.

For each longer fixture, a short run read the OLED repeatedly and sent Back after six seconds. A second run polled NTV1, read the OLED and repeatedly selected the library, moved the cursor in both directions and returned with Play. All three reached exact EOF. The table gives host time from sending Back to first observed phase 4 in the short run and PRF1 counters from the full run.

| Source | Back to phase 4 | Credited frames | Decoder peak | SD peak | Minimum software reserve |
| --- | ---: | ---: | ---: | ---: | ---: |
| 44.1 kHz MP3 | 519 ms | 1,984,500 | 10,505 µs | 2,868 µs | 112,086 µs |
| 48 kHz WAV | 556 ms | 2,160,000 | unavailable | 4,548 µs | 94,250 µs |
| 96 kHz FLAC | 668 ms | 4,320,000 | 231 µs | 8,205 µs | 34,000 µs |

All six runs reported MSP 112 bytes, PSP 6,464 bytes and zero deadline misses. The host timings include USB and polling overhead. Each malformed MP3, WAV and FLAC header displayed Audio Error and left the previous finished NTV1 record intact. Back dismissed each error. A subsequent valid 8 kHz mono MP3 reached the full 288,000 frames.

With Auto Advance restored, the four-file album played three times with status polling and OLED reads. Each pass showed three distinct frame-count starts at 48 kHz with totals of 96,000 each, then a rate change to 44.1 kHz and exact EOF at 88,200 frames. No sampled fault, underflow, cleanup error or terminal miss was reported. This does not establish gapless wire output.

## Catalog navigation

With 44.1 kHz MP3 playing, USB Select switched to browsing. The host navigated from Files to Artists, turned ten steps forward and back, then repeated the exercise in Albums. The host sampled NTV1 before each action and after reading the OLED. All eleven paired observations advanced, from 344,640 frames before the first action to 808,320 after returning to Now Playing. Back stopped at 811,200 frames with no reported fault, underflow or cleanup error. The card had been remounted after both File sessions. Direct catalog RAM contents and clock routing are checked in the [linked simulator](../development/060-core.md). The physical USB observations cannot detect all possible writes to shared RAM.
