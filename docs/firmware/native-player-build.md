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

Standard hardware boots idle in Live Control with codec IRQ selected (NTC1 route 2). The headphone stage stays down until Play. NTC1 supports queries and idle requests for route 2, and rejects routes 0 and 1. The retained non-IRQ builds boot digital-only. The private `bench-gain` build also boots digital-only and retains bench route selection. [Native output on boot](../deploy.md#native-output-on-boot)

The IRQ renderer passes left-justified PCM to direct and linked DMA at unity gain. The standard wheel uses linked stereo codec attenuation. At 1–100%, the target spans code 145 (−72.5 dB) to code 0 (0 dB), rounded to the nearest half dB. Zero mutes while playback advances. **Settings → Volume Limit** caps the target, and a new headphone session starts at no more than 15%. Virtual Nano runs the same engine in 152 KiB; the simulator applies the modeled CS43131 attenuation and mute to host output. [Volume behavior](../development/music.md#now-playing)

Muted CS43131 setup uses `BENCH_VOLUME` (120, −60 dB). At startup and after Pause, the renderer sends silence and holds queued source frames until the codec confirms unmute at code 145, the first live ramp setting. A failed update attempts emergency mute and faults the player. If both mute attempts fail verification, the player quarantines immediately.

## v0.2.7 unmute timing

An update that unmutes the codec has a 30 ms allowance for the gain and unmute transfers together. Steady updates and emergency mute retain their 15 ms allowance. Gain and unmute readbacks must succeed before the renderer releases source PCM. NTV1 word 13 distinguishes the two paths that report fault 63. [Codec update detail](#codec-update-detail)

**Historical replay harness, removed in v0.3.0.** The retired Python verifier used `--unmute-delay-ms 10` to add 10 ms to the nominal 11 ms unmute and check that it succeeds, and `--fault unmute-deadline` to check deadline expiry and cleanup. The v0.2.7 linked replay verified delayed unmute, bounded failure, emergency mute and cleanup. Current Rust linked tests cover codec gating, unmute readback faults and stuck-DMA faults in [sim/tests/audible.rs](../../sim/tests/audible.rs).

Linked replays of the verified v0.2.7 ELF from `98feb5a` passed with `--unmute-delay-ms 10`. PULSE unmuted at 21.444 ms and completed all 8,193 fixture frames. “01. Here” unmuted at 21.420 ms and stopped cleanly at 11,520 frames. The `--fault unmute-deadline` replay reported fault 63 at 36.013 ms on transfer 6 with the whole-update deadline flag set. It released zero source frames and verified bounded emergency mute and clean retirement. Logs are in `target/here027-python-{delay-10,here-10,timeout-final}.log`.

On HW 1.0.0, the first successful unmute took 19.481 ms at the fresh 15% start and 19.475 ms on the 1% same-boot restart. Both measured intervals exceeded the old 15 ms budget. The v0.2.6 telemetry lacked separate error provenance for whole-update and transfer-level timeouts. The 0% to 1% check used advancing frames and clean status. NTV1 retained the first unmute timing for that play. [Bench record](../deploy.md#rx192-physical-qualification)

## v0.2.6 validation

The standard linked replay covers route 2 startup, Stop, restart, and output faults. The archived results below describe earlier builds. The earlier quarter-scale budget15 builds allow 15 ms per live codec I/O attempt while servicing TX. The ELF identities in `target/bench026/logs/` match the builds used for these offline results.

| Replay logs | Result |
| --- | --- |
| `budget15-*` | Modeled idle boot, Loader reset, USB reset and idle route changes passed with route 1 on the default build and route 2 on the qualification build. |
| `restart15.log` | At 96 kHz, Stop completed cleanly and same-boot restart reached EOF with all 8,193 stereo frames. |
| `qualified88-15.log` | At 88.2 kHz, mode 2 played all 8,193 stereo frames from qualified boot without a Live route change. |
| `wheel15-retry.log` | At 96 kHz, wheel changes, the 50% limit, zero mute and pause/resume passed. Playback reached EOF with all 98,305 stereo frames, zero faults and zero underflows. |
| `readback15.log` | Injected gain readback mismatch reported fault 67 and completed cleanup. |
| `nack15.log` | Persistent gain-bus NACK quarantined playback with phase 6 and fault 72 in NTV1 words 4 and 9. |

**Historical commands, removed in v0.3.0.** From the repository root, the retired Python replay driver ran the linked replays with the budget15 ELFs. These commands targeted the archived ELFs. Current Rust linked tests are in [sim/tests/audible.rs](../../sim/tests/audible.rs) and [sim/tests/dual_core.rs](../../sim/tests/dual_core.rs).

```sh
default_elf=target/bench026/candidate/opendac-native.elf
qualified_elf=target/bench026/offline/codec-boot-qualified.elf
logs=target/bench026/logs
mkdir -p "$logs"
replay() {
    target/board-venv/bin/python -Bu board/hello/live_engine_irq_verify.py --profile menu192-native "$@"
}
replay "$default_elf" --legacy-routes --codec-irq --volume-lifecycle > "$logs/volume-lifecycle-replay.log" 2>&1
replay "$default_elf" --legacy-routes --codec-irq --fault gain-bus-nack > "$logs/nack15-replay.log" 2>&1
replay "$default_elf" --legacy-routes --codec-irq --fault gain-readback > "$logs/readback15-replay.log" 2>&1
replay "$qualified_elf" --qualified-boot --rate 88200 > "$logs/qualified88-15-replay.log" 2>&1
```

The private bench image completed the unloaded full-scale sweep and reached 0 dB at approximately 992/986 mV AC RMS with no visible clipping. Loaded output, distortion, the stock and v0.2.5 comparisons, and startup and Stop transients remain follow-up measurements. Physical install of the standard image, playback after USB reset and battery cold boot, and same-boot cross-rate playback need separate records. [Scope results](../verification/measure-tone.md#unloaded-full-scale-pcm-results) · [Physical evidence](../deploy.md#rx192-physical-qualification)

## Earlier playback evidence

Earlier experiments used a separate CALB Core B bring-up probe. The monitor's TXD1 trial sends finite silent blocks with disconnected I²S pads. It uses the inherited 48 MHz parent. The integrated player streams real FLAC with the boosted APLL profile, so the monitor checks and the offline package checks do not qualify sustained playback, native clock measurements, or output behavior. See [Core B qualification](../verification/core-qualification.md), [CAL handoff](cal-handoff.md), [DMA trial](../history/dma-trial.md), and [native trial results](../history/native-trials.md).

On HW 1.0.0, the d8 diagnostic and f9 full packages each completed the 16,416,000-frame 96 kHz recording without an underflow. The verified packages left 31,992 and 628 bytes before the high proof page, respectively. The f11 full build leaves 652 bytes and programs the final divider with the fractional source selected. The d10 sweep was a separate diagnostic image with 35,716 bytes of low RX margin. [Physical playback results](../history/native-trials.md#integrated-player)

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

### Historical native timing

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
