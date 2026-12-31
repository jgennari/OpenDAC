# Player diagnostics

The host samples USB Control while an operator drives playback. It sends no playback commands, clears no crash records and writes no firmware. A passing observation covers only the sampled digital counters. It cannot prove gapless audio, electrical safety, firmware identity or physical wire timing.

## Run on a Nano

Use a native host with Node.js 24, the Rust toolchain and the locked Cargo dependencies cached for offline use. Follow the [bench prerequisites](nano-bench.md#before-the-run). Leave the jack empty. Close other HID clients and connect one OpenDAC Live unit in Control mode. Record the installed image, unit, SD card and power source independently. The optional label is your note.

```sh
./scripts/qualify.sh --device nano --suite player --seconds 30 --label 'HW 1.0.0, SD A, WAV'
```

Start with a track selected. When sampling begins, start playback, let frames advance for several seconds and stop before the window closes. Leave the Nano idle for the final stack query. For a longer window set `--seconds` between 1 and 3600. Use a separate run per workload. Follow the [manual routine](nano-bench.md#playback-and-controls) for controls and transitions. A sampling interval can hide short faults and cannot establish input latency.

Keep the printed directory private. It contains `trace.raw`, `report.json` and `report.md`. Use `--out` with a new directory to choose another destination. Inspect the report and stderr on any nonzero exit. A failed or interrupted capture can leave partial evidence.

## Verify active PEQ sections

Add `--expect-peq-sections 10` to capture or replay to require ten retired
Wet sections at the final playback rate. Use one playback session per run.
Leave the intended setting active long enough for its PCM to retire before
stopping. The final PEQ1 reply reports the latest DMA-retired mode, section
count and revision. It also records the latest staged and published
revisions, the ramp flag, renderer peaks, reserve and event counters.
The final snapshot establishes the cascade at that retirement point.
Checking continuous PEQ activity or transitions requires multiple
observations. [PEQ1 wire layout](../development/0515-capture.md#peq1-wire-layout)

Older firmware can still pass the general player suite. A run that requires
a section count is incomplete when PEQ1 evidence is unavailable and fails
when the retired mode or count differs from the requirement.

## Reproduce offline

```sh
node --test scripts/qualify*.test.mjs
./scripts/qualify.sh --suite player --replay scripts/tests/fixtures/virtual-nano-0514.trace
```

The [v0.5.14 fixture](../../scripts/tests/fixtures/virtual-nano-0514.trace) comes from the linked Virtual Nano at `b1a1d0e`. It uses the endurance album's 48 kHz WAV. After boot and USB enumeration the harness queried health, crash, power and route, selected the WAV, sampled playback seven times, sent Back and collected terminal status, stacks and final health, crash and power. The old image rejected the timing query at sequence 13. Its error reply is omitted. Timestamps use simulated cycles at 48 MHz. Replay never connects to USB.

The separate [linked memory replay](metrics.md) on the same local baseline measured 5,424 bytes free in low RX, a 112-byte MSP peak and a 6,464-byte PSP peak. These are Core A stack measurements. They do not establish Core B memory ownership.

For the raw HID format see [capture details](../development/0515-capture.md). Run the [control benchmark](../development/0515-controls.md) separately to time simulated Pause, Resume, track switch and Stop.

See [report fields and pass criteria](../development/0515-report.md) for the decisions behind each status.

## Earlier physical capture on December 29

The v0.5.15 host tool observed one HW 1.0.0 unit over USB Control with the jack confirmed empty. The installed image returned RX224 proof `8db6112e / 2d19c975 / b6443dc5`. This identifies the layout. The exact installed commit was not verified. No firmware was installed.

A two-second idle run correctly returned incomplete. A 60-second supervised capture returned 450 NTV1 samples, including 120 in playing phase at 44.1 kHz. All 119 consecutive playing pairs advanced. The operator stopped at 699,840 credited frames, before EOF. Phase 4 reported zero first fault, DMA underflows, cleanup error and renderer detail. Health flags stayed at 3 with DAC ID `431310`, no crash record and running, unblocked power before and after. The final SD01 watermarks were MSP 0 and PSP 6,464 bytes. The zero is the device's reported value and does not establish unused stack space.

The installed image rejected PRF1. Its NTV1 worst input service time of 3,324 µs covers source input work. Decoder time, individual SD read latency, ready audio and deadline misses were unavailable. This run verifies host capture and the older protocol only. A [later run on build `3823b6d`](v0515-nano.md) returned PRF1 and reached the exact 96 kHz frame count. Independent timing, wire continuity and analog measurements remain open.

## Firmware counters

See the [PRF1 measurement definitions](../development/0515-metrics.md) before comparing runs. The final query describes the most recent native session, which may cover multiple gapless tracks. Use one session per capture. The minimum covers sampled software PCM only. A zero miss count does not establish positive timing margin at the DAC.

## Independent timing validation for v0.9.0

The [96 kHz hardware run](v0515-nano.md) recorded a 10.37 ms maximum SD read and a 9 ms minimum software reserve. These extrema have no common timestamp. Subtracting them cannot tell us how much audio remained when the longest read finished.

### Evidence to collect

Use one native session per capture. Record the installed commit and slot verification, board, power source, card, codec, rate, frame count and Auto Advance setting. Disable Auto Advance for single-track measurements and restore the original setting afterward. Keep the raw USB and instrument traces private.

| Check | Independent observation | Compare with PRF1 |
| --- | --- | --- |
| Decoder poll | Time entry to exit on Core B with a calibrated external timebase and aligned markers. | Compare the longest poll in the session. WAV should have no decoder sample. |
| SD read | Mark the start of each playback sector request and completion of its final copy, including pending retries. | Compare the longest successful request. SD bus activity alone omits software time. |
| Software reserve | Trace validated frame arrivals and withdrawals, including partial staging, at PCM service boundaries. | Reconstruct the minimum eligible frame count and convert using the output rate. Exclude pause, prefill and final drain. |
| Terminal miss | Correlate a late refill or starvation with the output timeline and the terminal playback fault. | Require zero before the event, one after retirement and one again on a second read. A fresh native session must start clear once PCM service begins. |

Before the run, record instrument resolution, clock uncertainty and marker overhead. Bound the allowed difference from these and the firmware's whole-microsecond rounding. Keep results inconclusive if event boundaries cannot be aligned, the capture drops events or a timer can wrap during the measured interval. A USB polling interval cannot resolve individual decoder polls.

### Bench readiness

The standard USB capture reads PRF1 once at the end. Multiple reads and synchronized markers require a separate instrumented bench setup. Verify probe points, ground and voltage domains before attaching instruments. Leave the jack empty. Start with clean WAV and FLAC controls, then repeat with MP3. Confirm a clean stop and idle device between sessions.

Keep fault injection in Virtual Nano until a bounded, recoverable bench method is available. On hardware, retain a separate clean control and require independent evidence of a missed refill before scoring the counter. An unrelated DMA bus error is a negative control. A deliberate miss should fail the normal playback report even when the counter behaves correctly. Track analog output separately under [analog evidence](analog-evidence.md).
