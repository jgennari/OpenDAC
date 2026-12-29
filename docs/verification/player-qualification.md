# Player diagnostics

The host samples USB Control while an operator drives playback. It sends no playback commands, clears no crash records and writes no firmware. A passing observation covers only the sampled digital counters. It cannot prove gapless audio, electrical safety, firmware identity or physical wire timing.

## Run on a Nano

Use a native host with Node.js 24, the Rust toolchain and the locked Cargo dependencies cached for offline use. Follow the [bench prerequisites](nano-bench.md#before-the-run). Leave the jack empty. Close other HID clients and connect one OpenDAC Live unit in Control mode. Record the installed image, unit, SD card and power source independently. The optional label is your note.

```sh
./scripts/qualify.sh --device nano --suite player --seconds 30 --label 'HW 1.0.0, SD A, WAV'
```

Start with a track selected. When sampling begins, start playback, let frames advance for several seconds and stop before the window closes. Leave the Nano idle for the final stack query. For a longer window set `--seconds` between 1 and 3600. Use a separate run per workload. Follow the [manual routine](nano-bench.md#playback-and-controls) for controls and transitions. A sampling interval can hide short faults and cannot establish input latency.

Keep the printed directory private. It contains `trace.raw`, `report.json` and `report.md`. Use `--out` with a new directory to choose another destination. Inspect the report and stderr on any nonzero exit. A failed or interrupted capture can leave partial evidence.

## Reproduce offline

```sh
node --test scripts/qualify*.test.mjs
./scripts/qualify.sh --suite player --replay scripts/tests/fixtures/virtual-nano-0514.trace
```

The [v0.5.14 fixture](../../scripts/tests/fixtures/virtual-nano-0514.trace) comes from the linked Virtual Nano at `b1a1d0e`. It uses the endurance album's 48 kHz WAV. After boot and USB enumeration the harness queried health, crash, power and route, selected the WAV, sampled playback seven times, sent Back and collected terminal status, stacks and final health, crash and power. The old image rejected the timing query at sequence 13. Its error reply is omitted. Timestamps use simulated cycles at 48 MHz. Replay never connects to USB.

The separate [linked memory replay](metrics.md) on the same local baseline measured 5,424 bytes free in low RX, a 112-byte MSP peak and a 6,464-byte PSP peak. These are Core A stack measurements. They do not establish Core B memory ownership.

For the raw HID format see [capture details](../development/0515-capture.md). Run the [control benchmark](../development/0515-controls.md) separately to time simulated Pause, Resume, track switch and Stop.

See [report fields and pass criteria](../development/0515-report.md) for the decisions behind each status.

## Physical capture on December 29

The v0.5.15 host tool observed one HW 1.0.0 unit over USB Control with the jack confirmed empty. The installed image returned RX224 proof `8db6112e / 2d19c975 / b6443dc5`. This identifies the layout. The exact installed commit was not verified. No firmware was installed.

A two-second idle run correctly returned incomplete. A 60-second supervised capture returned 450 NTV1 samples, including 120 in playing phase at 44.1 kHz. All 119 consecutive playing pairs advanced. The operator stopped at 699,840 credited frames, before EOF. Phase 4 reported zero first fault, DMA underflows, cleanup error and renderer detail. Health flags stayed at 3 with DAC ID `431310`, no crash record and running, unblocked power before and after. The final SD01 watermarks were MSP 0 and PSP 6,464 bytes. The zero is the device's reported value and does not establish unused stack space.

The installed image rejected PRF1. Its NTV1 worst input service time of 3,324 µs covers source input work. Decoder time, individual SD read latency, ready audio and deadline misses were unavailable. This run verifies host capture and the older protocol only. Physical PRF1 verification, full-track continuity, wire captures and analog measurements remain open.

## Firmware counters

See the [PRF1 measurement definitions](../development/0515-metrics.md) before comparing runs. The final query describes the most recent native session, which may cover multiple gapless tracks. Use one session per capture. The minimum covers sampled software PCM only. A zero miss count does not establish positive timing margin at the DAC.
