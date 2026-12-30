# Hardware IRQ player build

The player binary uses the unified 224 KiB Cortex-M3 IRQ layout across both physical Echo Nano HW 1.0.0 and the emulator. [Build map](../build-map.md)

From the repository root, use Rust 1.96.0, the `thumbv7m-none-eabi` target, a C++ cross-compiler with a compatible archiver for MP3, and cached Cargo dependencies. Set `CARGO_TARGET_DIR` to choose a different output directory.

```sh
rustup target add thumbv7m-none-eabi
rustup component add llvm-tools-preview
cargo fetch --locked --target thumbv7m-none-eabi
./scripts/player.sh build
./scripts/player.sh path
```

The default ELF is at `target/player/thumbv7m-none-eabi/release/player`. CI runs the Rust memory verifier and linked playback, restart and injected-fault replays against the linked hardware ELF. Local fixture preparation and some sustained checks use the `flac` and `ffmpeg` command-line tools. [Hardware CI job](../../.github/workflows/check.yml)

For private bench packaging, the recipe uses `opendac-xtask package-hardware` and reads the installed-reference pointer from this checkout's `target/usb/backup-path`.

```sh
./scripts/player.sh build
./scripts/player.sh check
./scripts/player.sh bench-check
```

The recipe saves `opendac-player.elf` and `opendac-player.candidate` under `target/dist/firmware/` (or `target/player/package-output-irq/` when packaging directly). The local check audits linked RAM and verifies the saved candidate against its ELF. The bench check adds the Rust Loader replay of the saved installed reference and ELF. Add `--bench-gain` to build or check the opt-in package in `package-bench-gain/`. Keep both reported SHA-256 values for deployment preflight. For a receipt on the standard route 2 build or to qualify an existing ELF, use the [offline hardware verifier](../deploy.md#optional-offline-hardware-qualification).

## Playback and qualification modes

The v0.2.6 native SD path admits stereo 16- or 24-bit FLAC at 44.1, 48, 88.2 or 96 kHz, stereo PCM16 WAV at 48 kHz, and MP3. MP3 at 44.1 or 48 kHz uses its source rate. MP3 at 8, 11.025, 12, 16, 22.05, 24 or 32 kHz converts to 48 kHz. Route 2 uses linked IRQ DMA for 88.2 and 96 kHz FLAC. Lower-rate FLAC, WAV and MP3 use direct DMA. The separate USB DAC mode accepts 48 kHz PCM16, and USB File supports card reads and writes. [USB modes](usb-modes.md)

Standard hardware boots idle in **USB Control** with codec IRQ selected (NTC1 route 2). The headphone stage stays down until Play. NTC1 supports queries and idle requests for route 2, and rejects routes 0 and 1. The private `bench-gain` build boots digital-only and retains bench route selection. [Native output on boot](../history/pinned-deploy.md#native-output-on-boot)

The IRQ renderer passes left-justified PCM to direct and linked DMA at unity gain. The standard wheel uses linked stereo codec attenuation. At 1–100%, the target spans code 145 (−72.5 dB) to code 0 (0 dB), rounded to the nearest half dB. Zero mutes while playback advances. **Settings → Volume Limit** caps the target, and boot initializes it to 15%. Music retains its target across tracks, Stop and standby. Signal tools still start at no more than 15%. The emulator runs the exact same engine; the simulator applies the modeled CS43131 attenuation and mute to host output. [Volume behavior](../development/music.md#now-playing)

Muted CS43131 setup uses `BENCH_VOLUME` (120, −60 dB). At startup and after Pause, the renderer sends silence and holds queued source frames until the codec confirms unmute at code 145, the first live ramp setting. A failed update attempts emergency mute and faults the player. If both mute attempts fail verification, the player quarantines immediately.

## v0.2.7 unmute timing

An update that unmutes the codec has a 30 ms allowance for the gain and unmute transfers together. Steady updates and emergency mute retain their 15 ms allowance. Gain and unmute readbacks must succeed before the renderer releases source PCM. NTV1 word 13 distinguishes the two paths that report fault 63. [Codec update detail](#codec-update-detail)

The archived v0.2.7 linked replay verified delayed unmute, bounded failure, emergency mute and cleanup. Current Rust linked tests cover codec gating, unmute readback faults and stuck-DMA faults in [sim/tests/audible.rs](../../sim/tests/audible.rs).

Linked replays of the verified v0.2.7 ELF from `98feb5a` added 10 ms to the nominal 11 ms unmute and passed. PULSE unmuted at 21.444 ms and completed all 8,193 fixture frames. “01. Here” unmuted at 21.420 ms and stopped cleanly at 11,520 frames. The separate deadline-expiry replay reported fault 63 at 36.013 ms on transfer 6 with the whole-update deadline flag set. It released zero source frames and verified bounded emergency mute and clean retirement. Logs are in `target/here027-python-{delay-10,here-10,timeout-final}.log`.

On HW 1.0.0, the first successful unmute took 19.481 ms at the fresh 15% start and 19.475 ms on the 1% same-boot restart. Both measured intervals exceeded the old 15 ms budget. The v0.2.6 telemetry lacked separate error provenance for whole-update and transfer-level timeouts. The 0% to 1% check used advancing frames and clean status. NTV1 retained the first unmute timing for that play. [Bench record](../history/pinned-deploy.md#rx192-physical-qualification)

See the [earlier hardware player checks](../history/native-player-checks.md) for the v0.2.6 replay logs, earlier native-rate runs and retired commands.

## Core B RAM

The standalone package has one 224 KiB RX load at `[0x03050000, 0x03088000)` in SYSRAM1, with the high proof page at `0x03087000`. Before boosting the APLL, Core A stages 220 KiB of low RX from `[0x03050000, 0x03087000)` into `[0x01028000, 0x0105f000)` while CAL is held in reset. The mirror leaves 4 KiB in its HIGHRAM1 reservation. The fixed, page-aligned offset preserves PC-relative code and data references. Absolute references can still use the original image. CAL vectors, stack, mailbox and writable decoder state use a separate HIGHRAM0 reservation. [RX limits and evidence](firmware-size.md#what-limits-rx-size)

Warm resets can leave older bytes in the mirror. Admission checks the idle handoff and SRAM path, compares two scans for activity and confirms CAL reset. A two-word probe checks both mirror boundaries and the corresponding SYSRAM1 and HIGHRAM0 addresses, then verifies restoration. The player reuses an exact copy or replaces stable retained bytes and verifies the copy. These checks assume exclusive ownership after Loader handoff. Observed activity refuses startup with fault 8 and detail 16 before writes or the APLL change. A probe or copy failure reports startup detail 10 and quarantines the attempt.

The player enables the extra HIGHRAM response cycles before the boost and restores their inherited settings after CAL retirement and the idle clock transition. The copy can remain in SRAM for the next session.

## Reading native status

USB Control reports use version 1 and a little-endian sequence at bytes 2–3. NTC1 reports the selected route independently of headphone-stage power. Its read-only query uses opcode `0x15`, byte 4 equal to `0xff`, and zero padding. Set byte 4 to request a route while idle. Reply `0x95` carries `NTC1` at bytes 4–7, the mode at byte 8 (`0` direct codec, `1` digital-only, `2` codec IRQ), and the result at byte 9 (`0` success, `1` denied).

The opt-in `bench-gain` build uses NTG2 at opcode `0x19` and boots digital-only. Its 100% wheel baseline is code 61, preserving the compensated bench curve. Set request byte 4 to `0xff` to query or to an absolute half-dB attenuation code from 61 (−30.5 dB, restore baseline) through 0 (0 dB), with zero padding. Reply `0x99` carries `NTG2` at bytes 4–7 and target, verified applied, UI percentage, result (0 accepted, 1 denied) and route at bytes 8–12. Target and applied telemetry may reach code 145 during the live ramp. Code `0xff` means muted or unavailable. Louder requests retain the 2 dB step guard. [Bench gain procedure](../history/bench-gain.md)

The read-only NTV1 query uses opcode `0x14` and zero padding from byte 4. Reply `0x94` carries `NTV1` at bytes 4–7, then fourteen little-endian `u32` words at byte 8. The local control helper prints these in index order.

| Word | Meaning |
| --- | --- |
| 0 | Phase. 0 idle, 1 opening, 2 playing, 3 closing, 4 finished, 5 failed, 6 quarantined, 7 retiring storage and clocks |
| 1–3 | Rate in Hz, completed source frames, total source frames (0 if unknown) |
| 4–6 | First fault, DMA submission count, DMA underflows |
| 7–8 | Rolling IRQ timing (minimum FIFO words in the high byte, peak rearm ticks in the low 24 bits), Core B worker status |
| 9–11 | Cleanup error, longest completed compressed input transaction in µs on hardware, input read polls |
| 12 | DMA or renderer detail |
| 13 | Worker, startup or codec update detail. Fault 25 records the measured startup interval in µs. Bit 31 marks timed shutdown on a finished session. |

NTV1 phase 6 with word 9 equal to 72 means emergency mute could not be verified after two attempts. Word 4 preserves the first fault, either 72 if returned directly by the codec or the earlier transport fault. The player retains headphone-stage ownership and blocks route changes.

The muted startup cadence guard compares DMA completions four blocks apart (1,920 silent stereo frames). It expects 43,537 µs at 44.1 kHz, 40,000 µs at 48 kHz, 21,768 µs at 88.2 kHz and 20,000 µs at 96 kHz, with a tolerance of 500 µs. Fault 25 reports a mismatch before source PCM playback.

### High-rate SD buffering

The unified player uses an 8 KiB circular compressed read-ahead buffer and a 5,224-frame PCM reserve in the existing codec arena. The reserve stores both channels at 24-bit precision and restores the original 32-bit I²S words when staging DMA. At 96 kHz it holds 54.4 ms of PCM, up from 48.8 ms, before counting the staging block or published DMA banks. The compressed buffer can accept the next sector as soon as the decoder has freed enough space. Short FLAC metadata reads keep their seek behavior.

The player grants high-rate FLAC up to 320 µs per foreground input visit when the compressed buffer falls below half full or an outstanding read has taken at least 750 µs. High-rate visits with more headroom use 192 µs. Below 88.2 kHz, compressed audio uses 40 µs and [WAV uses 80 µs](../development/060-settingsaudio.md) to keep up with SD reads during OLED updates. Each visit also has a 32-poll ceiling, checks time between bounded polls and returns early when the buffer cannot accept more input. The full ring is the prefetch target. Its occupancy responds to the difference between the card's delivery rate and the decoder's consumption. Both physical hardware and the emulator execute this identical logic.

At 88.2 and 96 kHz on hardware, unmute waits for both the PCM startup reserve and at least 7 KiB of compressed read-ahead, with an EOF allowance. Live codec I/O continues to poll the renderer at 100 µs intervals, and steady updates also drain available worker PCM. The first louder step after unmute waits at least 40 ms. Later steps can run 20 ms apart while the PCM reserve is at least half full. A step becomes eligible after 160 ms from the previous gain write even during sustained pressure. Mute, quieter steps and reduced volume limits retain immediate eligibility. The rolling DMA fault still reports a genuine source underrun.

At 24 MHz in one-bit mode the payload portion of a sector takes about 171 µs. Command response, card latency, FAT and dispatch add to that time. The previously reported 96 kHz “Here” fault credited 1,067,040 frames (11.115 s), with 45,884 input polls and rolling-bank starvation (NTV1 word 12 equal to 10). Other runs reached the next track. The baseline “Malibu” failures at 7,200 frames (75 ms) at normal volume, versus 40 s observed at 1%, make startup gain traffic a workload to replay. A baseline 1% to 15% increase also reproduced starvation around 43 s into “Malibu.” These are device observations from the prior build. The poll count includes pending reads and cannot establish SD throughput. On the new hardware player, word 10 records the longest completed compressed input transaction in µs, including foreground scheduling and FAT work.

Run the [player build recipes](../build-map.md) and `cargo test --locked -p opendac-board --features audio-engine-output-irq --test native_pipeline --test native_source` to check the ring and a variable-latency source with short reads, delayed sectors and faults. For a digital bench check, play “Here” through normal-volume auto-advance into “Malibu,” exercise the wheel, and compare the final source frame counts and NTV1 fault, underflow and input timing words. Repeat with the same card and settings to sample intermittent stalls. The host tests and linked replays model digital behavior. Sustained throughput on the card and analog continuity require bench measurements.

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

### Local library build

The v0.5.3 [player recipe](../development/player-recipe.md) uses Rust size optimization for both packages. The earlier v0.5.2 trial used level 2 for the board library after [browser FLAC dropouts](../development/053-index.md#browser-playback-follow-up). Compact ARM EABI routines share byte, word and doubleword entry points for disjoint copies and overlap-safe moves. Run `cargo test -p opendac-board --features audio-engine-output-irq --bin player move_bytes` to check alignments and byte tails. Thumb MP3 kernels use the size profile except for polyphase synthesis, which keeps level 3. Keep the 192 KiB range, high proof page and 4 KiB margin unchanged. Validate the exact linked image with the full distribution checks, including MP3 rates, high-rate restart and sustained FLAC.

The standalone Thumb image supplies compact ARM EABI byte moves for overlapping ranges to leave space for directory traversal. Disjoint ranges use the existing copy routine. Run `cargo test -p opendac-board --features player --bin player overlapping_ranges` to compare both directions, alignment and tails against Rust slice moves. Replay the linked dual-core and endurance suites after changes to this code.
