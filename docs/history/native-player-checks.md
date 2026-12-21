# Earlier hardware player checks

These procedures and results describe earlier hardware player builds and the retired Python replay harness. For current replays, start with the [hardware player build](../firmware/hardware-player-build.md).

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

The private bench image completed the unloaded full-scale sweep and reached 0 dB at approximately 992/986 mV AC RMS with no visible clipping. Loaded output, distortion, the stock and v0.2.5 comparisons, and startup and Stop transients remain follow-up measurements. Physical install of the standard image, playback after USB reset and battery cold boot, and same-boot cross-rate playback need separate records. [Scope results](../verification/measure-tone.md#unloaded-full-scale-pcm-results) · [Physical evidence](pinned-deploy.md#rx192-physical-qualification)

## Earlier playback evidence

Earlier experiments used a separate CALB Core B bring-up probe. The monitor's TXD1 trial sends finite silent blocks with disconnected I²S pads. It uses the inherited 48 MHz parent. The integrated player streams real FLAC with the boosted APLL profile, so the monitor checks and the offline package checks do not qualify sustained playback, native clock measurements, or output behavior. See [Core B qualification](../verification/core-qualification.md), [CAL handoff](../firmware/cal-handoff.md), [DMA trial](dma-trial.md), and [native trial results](native-trials.md).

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

## Historical native timing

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

## Historical D10 clock sweep

The d10 diagnostic uses Live opcode `0x18`. Send payload `[0xff, mask]` before Play to enable sweep phases by bit. Mask `7` enables all three, `0` disables them, and `0xff` queries the current mask. The `NSC1` reply carries the mask at byte 8 and a busy flag at byte 9.

Send a one-byte phase index to read its cached `NSW1` page. Phase 0 runs on the inherited 48 MHz parent before boost, phase 1 runs after boost before CAL launch, and phase 2 runs after CAL launch before codec preparation. Each page carries fourteen little-endian `u32` words at byte 8. Words 0–7 contain timing for ten stereo frames on the test routes. Word 8 measures the incoming route when eligible, words 9–12 contain incoming register values, and word 13 reports the result (`2` means stop and restore verified). The local route definitions and status codes are in `target/launch/sweep.api`. Cached pages persist when the mask is disabled, so the pages printed in `d10nosweep.log` are from the earlier sweep.
