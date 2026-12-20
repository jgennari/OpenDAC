# Experimental native player at 152 KiB

From the repository root, run the opt-in recipe for the Nano's local native FLAC player.

```sh
./scripts/native-player.sh build
./scripts/native-player.sh check
./scripts/native-player.sh build --full
./scripts/native-player.sh check --full
./scripts/native-player.sh build --engine
./scripts/native-player.sh check --engine
```

Use a Rust toolchain with the `thumbv7m-none-eabi` target and the locked Cargo dependencies already cached. The recipe uses `target/board-venv/bin/python` with pyelftools and Unicorn. Set `PYTHON` to an absolute interpreter path to use a different environment. It reads saved `target/ref/NANO_*.img.raw` Loader references and the pinned stock `slot-0.bin` from the absolute directory recorded in `target/usb/backup-path`. These inputs are local files.

All three variants use the `menu152-player` profile. The default `live-native` build includes throughput diagnostics and omits MP3. `--full` selects `live-native-full`, which includes MP3 and uses tighter LLVM inlining and unrolling thresholds, machine outlining, and safe identical code folding to fit. The offline experimental `--engine` variant selects `audio-engine`, which includes `live-native-full` and uses the same compiler and linker options as `--full`. Use the existing release build and package entry points for the release player.

Set `CARGO_TARGET_DIR` to use a separate build and package root. The default is `target/launch/build-recipe`. Use the same root for build and check.

| Variant | Directory under `CARGO_TARGET_DIR` | Outputs |
| --- | --- | --- |
| Default | `package/` | `menu152-player.elf`, `menu152-player.candidate` |
| Full | `package-full/` | `menu152-player.elf`, `menu152-player.candidate` |
| Engine | `package-engine/` | `menu152-player.elf`, `menu152-player.candidate` |

Build runs the linked memory audit and the pinned NandBoot2 handoff checks, packages the Live ELF, prints file SHA-256 values, and checks the candidate against its ELF. Check repeats the memory audit, Loader handoff checks and candidate comparison on the saved pair without rebuilding. The Loader model checks the loaded RX bytes, stack pointer, vector-table address and reset target. It stops at the application entry.

The existing Live deployment preflight replays 16-bit FLAC through the legacy Core A FIFO path. Engine routes supported stereo 16-bit FLAC through Core B and native DMA, which requires a playback replay that models that route. The offline `--engine` check covers the image and Loader handoff. It provides no playback or deployment qualification.

## Playback and qualification modes

Native playback selects stereo 24-bit FLAC at 44,100, 48,000, 88,200 or 96,000 Hz from the local SD library. Engine also selects stereo 16-bit FLAC at those rates. All three experimental builds boot in Live Control with native digital-only mode selected. Digital-only still drives I²S to the codec while keeping PCM muted and the headphone stage down. The separate USB DAC mode accepts 48 kHz PCM16, and USB File exposes the card read-only. See [USB modes](usb-modes.md) and [native session](native-session.md).

CALB is the separate Core B bring-up probe. The monitor's TXD1 trial sends finite silent blocks with disconnected I²S pads. It uses the inherited 48 MHz parent. The integrated player streams real FLAC with the boosted APLL profile, so the monitor checks and the offline package checks do not qualify sustained playback, native clock measurements, or output behavior. See [Core B qualification](core-qualification.md), [CAL handoff](cal-handoff.md), [DMA trial](dma-trial.md), and [native trial results](native-trials.md).

On HW 1.0.0, the d8 diagnostic and f9 full packages each completed the 16,416,000-frame 96 kHz recording without an underflow. The verified packages left 31,992 and 628 bytes before the high proof page, respectively. The f11 full build leaves 652 bytes and programs the final divider with the fractional source selected. The d10 sweep was a separate diagnostic image with 35,716 bytes of low RX margin. [Physical playback results](native-trials.md#integrated-player)

The original recordings are `target/hires/88200.flac` and `target/hires/96000.flac`. Check the files independently of firmware or the playback model.

```sh
for rate in 88200 96000; do
    file="target/hires/$rate.flac"
    metaflac --show-sample-rate --show-channels --show-bps --show-total-samples "$file"
    flac -st "$file" || exit 1
done
```

Both originals lack a STREAMINFO MD5, so the integrity check covers FLAC decoding and frame checksums.

## Core B RAM

The package still has a single 152 KiB RX load in SYSRAM1. Before boosting the APLL, Core A stages low RX from `[0x03050000, 0x03075000)` into the reserved HIGHRAM1 window `[0x01030000, 0x01055000)` while CAL is held in reset. The fixed, page-aligned offset preserves PC-relative code and data references. Absolute references can still use the original image. CAL vectors, stack, mailbox and writable decoder state use a separate HIGHRAM0 reservation.

Warm resets can leave older bytes in the mirror. Admission checks the idle handoff and SRAM path, compares two scans for activity and confirms CAL reset. A two-word probe checks both mirror boundaries and the corresponding SYSRAM1 and HIGHRAM0 addresses, then verifies restoration. The player reuses an exact copy or replaces stable retained bytes and verifies the copy. These checks assume exclusive ownership after Loader handoff. Observed activity refuses startup with fault 8 and detail 16 before writes or the APLL change. A probe or copy failure reports startup detail 10 and quarantines the attempt.

The player enables the extra HIGHRAM response cycles before the boost and restores their inherited settings after CAL retirement and the idle clock transition. The copy can remain in SRAM for the next session.

## Reading native status

Live reports use version 1 and a little-endian sequence at bytes 2–3. NTC1 is the mode report. Its read-only query uses opcode `0x15`, byte 4 equal to `0xff`, and zero padding. Reply `0x95` carries `NTC1` at bytes 4–7, the mode at byte 8 (`1` digital-only, `0` experimental audible), and the result at byte 9 (`0` success, `1` busy). The qualification mode is `1`.

The read-only NTV1 query uses opcode `0x14` and zero padding from byte 4. Reply `0x94` carries `NTV1` at bytes 4–7, then fourteen little-endian `u32` words at byte 8. The local control helper prints these in index order.

| Word | Meaning |
| --- | --- |
| 0 | Phase. 0 idle, 1 opening, 2 playing, 3 closing, 4 finished, 5 failed, 6 quarantined, 7 retiring storage and clocks |
| 1–3 | Rate in Hz, completed source frames, total source frames (0 if unknown) |
| 4–6 | First fault, DMA submission count, DMA underflows |
| 7–8 | Maximum main service gap in µs, Core B worker status |
| 9–11 | Cleanup error, longest input service in µs, input service calls |
| 12–13 | DMA or renderer detail, worker or startup detail (word 13 holds the measured interval in µs on fault 25, and bit 31 marks timed shutdown on a finished session) |

The muted startup cadence guard compares DMA completions four blocks apart (1,920 silent stereo frames). It expects 43,537 µs at 44.1 kHz, 40,000 µs at 48 kHz, 21,768 µs at 88.2 kHz and 20,000 µs at 96 kHz, with a tolerance of 500 µs. Fault 25 reports a mismatch before source PCM playback.

Only `live-native` answers the read-only NTM1 query, opcode `0x17` with zero padding from byte 4. Reply `0x97` carries `NTM1` at bytes 4–7 and fourteen little-endian `u32` words from byte 8.

| Word | Meaning |
| --- | --- |
| 0 | Core A playing elapsed time in µs |
| 1–3 | FAT file bytes, bytes delivered through the mailbox (both include metadata), accepted stereo PCM frames |
| 4–6 | CAL elapsed, work and input-wait time in units of 256 private SysTick core cycles |
| 7–9 | Maximum interval between post-FAT input polls, cumulative and longest observed input request wait in µs |
| 10 | Pending FAT polls |
| 11 | Longest observed PCM mailbox empty interval after first PCM, in µs |
| 12–13 | Longest playing render gap and elapsed time at its end, in µs |

CAL timing begins at worker entry, before the Core A playing timer, and the worker can publish again on teardown. Use paired live NTM1 samples from the same active playing interval. Take the modulo-`2^32` deltas for words 4–6. Multiply the CAL elapsed delta by 256 and divide by the simultaneous Core A playing-time delta in word 0 to estimate CAL MHz. CAL PCM backpressure is the elapsed delta less the work and input-wait deltas, subject to quantization. A snapshot can be stale if publication is interrupted. The diagnostic report caches the last valid snapshot across sampling races and retirement.

Core A's observed wait covers outstanding mailbox input requests. NTM1 counts frames accepted by the renderer. NTV1 word 2 counts completed source PCM frames. NTV1 word 10 measures the longest FAT read call in the diagnostic build and is zero in the full build.

Cleanup error `11` is a DMA abort timeout and leaves the player quarantined. Read the original DMA detail as `stats[12] & 0xff` and the last halt gate as `(stats[12] >> 8) & 0xff`. Gate 0 has no recorded stage. Gates 1–11 are, in order, natural silent drain, suspend acknowledgement, DMA FIFO empty, channel disable, I²S request disable, serializer stop, I²S clear self-reset, I²S FIFO empty, TX underrun clear, DMA event clear, and DMA global config restore. Older captures without halt-gate instrumentation cannot identify the stage from cleanup error 11 alone.

## D10 clock sweep

The d10 diagnostic uses Live opcode `0x18`. Send payload `[0xff, mask]` before Play to enable sweep phases by bit. Mask `7` enables all three, `0` disables them, and `0xff` queries the current mask. The `NSC1` reply carries the mask at byte 8 and a busy flag at byte 9.

Send a one-byte phase index to read its cached `NSW1` page. Phase 0 runs on the inherited 48 MHz parent before boost, phase 1 runs after boost before CAL launch, and phase 2 runs after CAL launch before codec preparation. Each page carries fourteen little-endian `u32` words at byte 8. Words 0–7 contain timing for ten stereo frames on the test routes. Word 8 measures the incoming route when eligible, words 9–12 contain incoming register values, and word 13 reports the result (`2` means stop and restore verified). The local route definitions and status codes are in `target/launch/sweep.api`. Cached pages persist when the mask is disabled, so the pages printed in `d10nosweep.log` are from the earlier sweep.
