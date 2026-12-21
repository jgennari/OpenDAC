# Hardware IRQ player build

`audio-engine-output-irq` is the shared player engine. The hardware bench build for Echo Nano HW 1.0.0 uses the 192 KiB `menu192-native` layout, boots idle on codec IRQ route 2, and starts in digital-only mode only in the retained/bench-gain recipes. The Virtual Nano download uses the same engine compiled with the 152 KiB `menu152-player` layout. [Build map](../build-map.md)

Build the same ELF as CI with Rust 1.96.0, the `thumbv7m-none-eabi` target, Clang/LLVM and cached Cargo dependencies. Set `CARGO_TARGET_DIR` to choose a build directory.

```sh
rustup target add thumbv7m-none-eabi
rustup component add llvm-tools-preview
cargo fetch --locked --target thumbv7m-none-eabi
export CARGO_TARGET_DIR="$PWD/target/hardware-player"
export ECHOLAB_REFRESH_SIM=0
./scripts/native-player.sh ci
```

The ELF is at `$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu`. CI runs the Rust memory verifier and the linked playback, restart and injected-fault replays against that ELF. Local fixture preparation and optional sustained checks use the `flac` and `ffmpeg` command-line tools. [Hardware CI job](../../.github/workflows/check.yml)

For local bench packaging, use the Rust `echolab-xtask` packager. It reads the installed-reference pointer from the current worktree’s `target/usb/backup-path`.

```sh
./scripts/native-player.sh build
./scripts/native-player.sh check
```

The recipe saves `opendac-native.elf` and `opendac-native.candidate` under `$CARGO_TARGET_DIR/package-output-irq/`. The local check reuses the saved pair, audits linked RAM and verifies the candidate against its ELF. Use `./scripts/native-player.sh bench-check` (with `--bench-gain` for that package) to add the pinned Loader and installed-reference replays. To qualify an existing ELF directly or generate a replay receipt for a standard route 2 build, use the [optional offline verifier](../deploy.md#optional-offline-hardware-qualification). Keep both reported SHA-256 values for deployment preflight. [Bench deployment](../deploy.md)

## Playback and qualification modes

The v0.2.6 native SD path admits stereo 16- or 24-bit FLAC at 44.1, 48, 88.2 or 96 kHz, stereo PCM16 WAV at 48 kHz, and MP3. MP3 at 44.1 or 48 kHz uses its source rate. MP3 at 8, 11.025, 12, 16, 22.05, 24 or 32 kHz converts to 48 kHz. Route 2 uses linked IRQ DMA for 88.2 and 96 kHz FLAC. Lower-rate FLAC, WAV and MP3 use direct DMA. The separate USB DAC mode accepts 48 kHz PCM16, and USB File exposes the card read-only. [USB modes](usb-modes.md)

Standard hardware boots idle in Live Control with codec IRQ selected (NTC1 route 2). The headphone stage stays down until Play. NTC1 supports queries and idle requests for route 2, and rejects routes 0 and 1. The retained non-IRQ builds boot digital-only. The private `bench-gain` build also boots digital-only and retains bench route selection. [Native output on boot](../history/pinned-deploy.md#native-output-on-boot)

The IRQ renderer passes left-justified PCM to direct and linked DMA at unity gain. The standard wheel uses linked stereo codec attenuation. At 1–100%, the target spans code 145 (−72.5 dB) to code 0 (0 dB), rounded to the nearest half dB. Zero mutes while playback advances. **Settings → Volume Limit** caps the target, and a new headphone session starts at no more than 15%. Virtual Nano runs the same engine in 152 KiB; the simulator applies the modeled CS43131 attenuation and mute to host output. [Volume behavior](../development/music.md#now-playing)

Muted CS43131 setup uses `BENCH_VOLUME` (120, −60 dB). At startup and after Pause, the renderer sends silence and holds queued source frames until the codec confirms unmute at code 145, the first live ramp setting. A failed update attempts emergency mute and faults the player. If both mute attempts fail verification, the player quarantines immediately.

## v0.2.7 unmute timing

An update that unmutes the codec has a 30 ms allowance for the gain and unmute transfers together. Steady updates and emergency mute retain their 15 ms allowance. Gain and unmute readbacks must succeed before the renderer releases source PCM. NTV1 word 13 distinguishes the two paths that report fault 63. [Codec update detail](#codec-update-detail)

**Historical replay harness, removed in v0.3.0.** The retired Python verifier used `--unmute-delay-ms 10` to add 10 ms to the nominal 11 ms unmute and check that it succeeds, and `--fault unmute-deadline` to check deadline expiry and cleanup. The v0.2.7 linked replay verified delayed unmute, bounded failure, emergency mute and cleanup. Current Rust linked tests cover codec gating, unmute readback faults and stuck-DMA faults in [sim/tests/audible.rs](../../sim/tests/audible.rs).

Linked replays of the verified v0.2.7 ELF from `98feb5a` passed with `--unmute-delay-ms 10`. PULSE unmuted at 21.444 ms and completed all 8,193 fixture frames. “01. Here” unmuted at 21.420 ms and stopped cleanly at 11,520 frames. The `--fault unmute-deadline` replay reported fault 63 at 36.013 ms on transfer 6 with the whole-update deadline flag set. It released zero source frames and verified bounded emergency mute and clean retirement. Logs are in `target/here027-python-{delay-10,here-10,timeout-final}.log`.

On HW 1.0.0, the first successful unmute took 19.481 ms at the fresh 15% start and 19.475 ms on the 1% same-boot restart. Both measured intervals exceeded the old 15 ms budget. The v0.2.6 telemetry lacked separate error provenance for whole-update and transfer-level timeouts. The 0% to 1% check used advancing frames and clean status. NTV1 retained the first unmute timing for that play. [Bench record](../history/pinned-deploy.md#rx192-physical-qualification)

See the [earlier hardware player checks](../history/native-player-checks.md) for the v0.2.6 replay logs, earlier native-rate runs and retired commands.

## Core B RAM

The standalone package has one 192 KiB RX load at `[0x03050000, 0x03080000)` in SYSRAM1, with the high proof page at `0x0307f000`. Before boosting the APLL, Core A stages 188 KiB of low RX from `[0x03050000, 0x0307f000)` into `[0x01030000, 0x0105f000)` while CAL is held in reset. The mirror leaves 4 KiB in its HIGHRAM1 reservation. The fixed, page-aligned offset preserves PC-relative code and data references. Absolute references can still use the original image. CAL vectors, stack, mailbox and writable decoder state use a separate HIGHRAM0 reservation. [RX limits and evidence](firmware-size.md#what-limits-rx-size)

Warm resets can leave older bytes in the mirror. Admission checks the idle handoff and SRAM path, compares two scans for activity and confirms CAL reset. A two-word probe checks both mirror boundaries and the corresponding SYSRAM1 and HIGHRAM0 addresses, then verifies restoration. The player reuses an exact copy or replaces stable retained bytes and verifies the copy. These checks assume exclusive ownership after Loader handoff. Observed activity refuses startup with fault 8 and detail 16 before writes or the APLL change. A probe or copy failure reports startup detail 10 and quarantines the attempt.

The player enables the extra HIGHRAM response cycles before the boost and restores their inherited settings after CAL retirement and the idle clock transition. The copy can remain in SRAM for the next session.

## Reading native status

Live reports use version 1 and a little-endian sequence at bytes 2–3. NTC1 reports the selected route independently of headphone-stage power. Its read-only query uses opcode `0x15`, byte 4 equal to `0xff`, and zero padding. Set byte 4 to request a route while idle. Reply `0x95` carries `NTC1` at bytes 4–7, the mode at byte 8 (`0` direct codec, `1` digital-only, `2` codec IRQ), and the result at byte 9 (`0` success, `1` denied).

The opt-in `bench-gain` build uses NTG2 at opcode `0x19` and boots digital-only. Its 100% wheel baseline is code 61, preserving the compensated bench curve. Set request byte 4 to `0xff` to query or to an absolute half-dB attenuation code from 61 (−30.5 dB, restore baseline) through 0 (0 dB), with zero padding. Reply `0x99` carries `NTG2` at bytes 4–7 and target, verified applied, UI percentage, result (0 accepted, 1 denied) and route at bytes 8–12. Target and applied telemetry may reach code 145 during the live ramp. Code `0xff` means muted or unavailable. Louder requests retain the 2 dB step guard. [Bench gain procedure](../history/bench-gain.md)

The read-only NTV1 query uses opcode `0x14` and zero padding from byte 4. Reply `0x94` carries `NTV1` at bytes 4–7, then fourteen little-endian `u32` words at byte 8. The local control helper prints these in index order.

| Word | Meaning |
| --- | --- |
| 0 | Phase. 0 idle, 1 opening, 2 playing, 3 closing, 4 finished, 5 failed, 6 quarantined, 7 retiring storage and clocks |
| 1–3 | Rate in Hz, completed source frames, total source frames (0 if unknown) |
| 4–6 | First fault, DMA submission count, DMA underflows |
| 7–8 | Maximum main service gap in µs, Core B worker status |
| 9–11 | Cleanup error, longest input service in µs, input service calls |
| 12 | DMA or renderer detail |
| 13 | Worker, startup or codec update detail. Fault 25 records the measured startup interval in µs. Bit 31 marks timed shutdown on a finished session. |

NTV1 phase 6 with word 9 equal to 72 means emergency mute could not be verified after two attempts. Word 4 preserves the first fault, either 72 if returned directly by the codec or the earlier transport fault. The player retains headphone-stage ownership and blocks route changes.

The muted startup cadence guard compares DMA completions four blocks apart (1,920 silent stereo frames). It expects 43,537 µs at 44.1 kHz, 40,000 µs at 48 kHz, 21,768 µs at 88.2 kHz and 20,000 µs at 96 kHz, with a tolerance of 500 µs. Fault 25 reports a mismatch before source PCM playback.

### Codec update detail

Decode NTV1 word 13 as a codec update when bit 30 is set.

| Bits | Meaning |
| --- | --- |
| 31 | Reserved for shutdown timing |
| 30 | Codec update marker |
| 29 | Whole-update deadline expired |
| 27–24 | Transfer index. Gain write, select and read are 1–3. Unmute write, select and read are 4–6. |
| 23–16 | Original fault code |
| 15–0 | Elapsed update time in µs, capped at 65,535 |

Both timeout paths keep fault 63 in word 4. Bit 29 distinguishes the whole-update deadline from a transfer-level timer failure. A successful unmute records zero for the transfer and fault fields.

Cleanup error `11` is a DMA abort timeout and leaves the player quarantined. Read the original DMA detail as `stats[12] & 0xff` and the last halt gate as `(stats[12] >> 8) & 0xff`. Gate 0 has no recorded stage. Gates 1–11 are, in order, natural silent drain, suspend acknowledgement, DMA FIFO empty, channel disable, I²S request disable, serializer stop, I²S clear self-reset, I²S FIFO empty, TX underrun clear, DMA event clear, and DMA global config restore. Older captures without halt-gate instrumentation cannot identify the stage from cleanup error 11 alone.
