# Hardware IRQ player build

`audio-engine-output-irq` is the hardware bench player for Echo Nano HW 1.0.0. For v0.2.5 it defaults to the 192 KiB `menu192-native` layout and starts in digital-only mode. The Virtual Nano download uses `live-player` and `menu152-player` (152 KiB). [Build map](build-map.md)

Build the same ELF as CI with Rust 1.96.0, the `thumbv7m-none-eabi` target, Clang/LLVM and cached Cargo dependencies. Set `CARGO_TARGET_DIR` to choose a build directory.

```sh
rustup target add thumbv7m-none-eabi
rustup component add llvm-tools-preview
cargo fetch --locked --target thumbv7m-none-eabi
export CARGO_TARGET_DIR="$PWD/target/hardware-player"
export ECHOLAB_REFRESH_SIM=0
./scripts/native-player.sh ci
```

The ELF is at `$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu`. CI runs the memory verifier and the output-mode, playback, restart and fault replays against that ELF. The playback verifier uses the Rust toolchain’s `llvm-objdump`, plus the `flac` and `ffmpeg` command-line tools. [Hardware CI job](../.github/workflows/check.yml)

For local bench packaging, use Python with pyelftools and Unicorn, the saved stock reference and the pinned `target/ref/NANO_*.img.raw` Loader inputs.

```sh
./scripts/native-player.sh build
./scripts/native-player.sh check
```

The recipe saves `opendac-native.elf` and `opendac-native.candidate` under `$CARGO_TARGET_DIR/package-output-irq/`. The local check reuses the saved pair, audits linked RAM, replays the pinned Loader fixtures and verifies the candidate against its ELF. Keep both reported SHA-256 values for deployment preflight. [Bench deployment](deploy.md)

## Playback and qualification modes

The IRQ player selects stereo 16- or 24-bit FLAC at 44,100, 48,000, 88,200 or 96,000 Hz from the local SD library. It boots in Live Control with digital-only mode selected. Digital-only still drives I²S to the codec while keeping PCM muted and the headphone stage down. The separate USB DAC mode accepts 48 kHz PCM16, and USB File exposes the card read-only. See [USB modes](usb-modes.md) and [native session](native-session.md).

Earlier experiments used a separate CALB Core B bring-up probe. The monitor's TXD1 trial sends finite silent blocks with disconnected I²S pads. It uses the inherited 48 MHz parent. The integrated player streams real FLAC with the boosted APLL profile, so the monitor checks and the offline package checks do not qualify sustained playback, native clock measurements, or output behavior. See [Core B qualification](core-qualification.md), [CAL handoff](cal-handoff.md), [DMA trial](dma-trial.md), and [native trial results](native-trials.md).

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

The standalone package has one 192 KiB RX load at `[0x03050000, 0x03080000)` in SYSRAM1, with the high proof page at `0x0307f000`. Before boosting the APLL, Core A stages 188 KiB of low RX from `[0x03050000, 0x0307f000)` into `[0x01030000, 0x0105f000)` while CAL is held in reset. The mirror leaves 4 KiB in its HIGHRAM1 reservation. The fixed, page-aligned offset preserves PC-relative code and data references. Absolute references can still use the original image. CAL vectors, stack, mailbox and writable decoder state use a separate HIGHRAM0 reservation. [RX limits and evidence](firmware-size.md#what-limits-rx-size)

Warm resets can leave older bytes in the mirror. Admission checks the idle handoff and SRAM path, compares two scans for activity and confirms CAL reset. A two-word probe checks both mirror boundaries and the corresponding SYSRAM1 and HIGHRAM0 addresses, then verifies restoration. The player reuses an exact copy or replaces stable retained bytes and verifies the copy. These checks assume exclusive ownership after Loader handoff. Observed activity refuses startup with fault 8 and detail 16 before writes or the APLL change. A probe or copy failure reports startup detail 10 and quarantines the attempt.

The player enables the extra HIGHRAM response cycles before the boost and restores their inherited settings after CAL retirement and the idle clock transition. The copy can remain in SRAM for the next session.

## Reading native status

Live reports use version 1 and a little-endian sequence at bytes 2–3. NTC1 is the mode report. Its read-only query uses opcode `0x15`, byte 4 equal to `0xff`, and zero padding. Reply `0x95` carries `NTC1` at bytes 4–7, the mode at byte 8 (`1` digital-only, `0` direct audible, `2` codec-output IRQ for admitted high-rate tracks), and the result at byte 9 (`0` success, `1` busy). The qualification mode is `1`.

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

The retired `live-native` firmware answered the read-only NTM1 query, opcode `0x17` with zero padding from byte 4. Reply `0x97` carries `NTM1` at bytes 4–7 and fourteen little-endian `u32` words from byte 8.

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

## Historical D10 clock sweep

The d10 diagnostic uses Live opcode `0x18`. Send payload `[0xff, mask]` before Play to enable sweep phases by bit. Mask `7` enables all three, `0` disables them, and `0xff` queries the current mask. The `NSC1` reply carries the mask at byte 8 and a busy flag at byte 9.

Send a one-byte phase index to read its cached `NSW1` page. Phase 0 runs on the inherited 48 MHz parent before boost, phase 1 runs after boost before CAL launch, and phase 2 runs after CAL launch before codec preparation. Each page carries fourteen little-endian `u32` words at byte 8. Words 0–7 contain timing for ten stereo frames on the test routes. Word 8 measures the incoming route when eligible, words 9–12 contain incoming register values, and word 13 reports the result (`2` means stop and restore verified). The local route definitions and status codes are in `target/launch/sweep.api`. Cached pages persist when the mask is disabled, so the pages printed in `d10nosweep.log` are from the earlier sweep.
