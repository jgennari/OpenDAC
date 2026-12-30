# OpenDAC firmware roadmap

**Goal** — On Echo Nano HW 1.0.0, open Player from Home and play a track on battery without a Mac or a full-card scan. Keep signal tools and USB control available on the same device.

## How to update this roadmap

**All updates to the roadmap must happen on the `main` branch.**

1. **Plan** — Keep releases in version order, next first. Use `## vX.Y.Z — Outcome` and one `- [ ]` per testable result. Put work without a target under [Unscheduled](#unscheduled).
2. **Verify** — Include evidence in `docs/` with the feature commit. Once the feature lands on `main`, mark verified results `- [x]` here and link to the evidence. Track simulator, digital hardware and measured analog checks separately. Leave unverified checks open.
3. **Release** — Move open items to their next target or Unscheduled. Archive finished milestones [newest first](docs/history/roadmap.md). Update the [baseline](#verified-baseline) and [changelog](CHANGELOG.md).

## v0.6.0 — Digital player & signal-tool qualification on HW 1.0.0

The [installed candidate](docs/verification/v060-installed.md) reached exact 96 kHz EOF on one Nano. Use one Nano, the current SD card, a Mac and Virtual Nano for this milestone. [Instrumented and multi-card checks](#instrumented-player-and-signal-tool-checks) remain required for v0.9.0. Keep headphones and speakers disconnected pending [electrical qualification](docs/verification/analog-evidence.md). See [completed checks](docs/history/roadmap.md#completed-checks-across-milestones).

### Timing validation in Virtual Nano

- [x] Reproduce [one missed deadline in Virtual Nano](docs/development/060-deadline.md). A 60 ms foreground stall drained the FIFO and registered one miss. A DMA bus error registered zero. [Recovery](docs/development/060-recovery.md) muted and retired output, then restarted from frame zero with a clear counter.

### Next hardware checks

- [x] [Verify settings on internal storage](docs/verification/v060-installed.md#internal-settings-and-restart) without SD across shutdown, battery restart and USB File. The restored 30-second timeout matched the checked record.
- [x] [Isolate two idle settings saves](docs/verification/v060-controls.md#idle-settings) on hardware. The forced count stayed zero. [Linked replay](docs/development/060-idle.md) covered interrupted creation, update and retry.
- [x] [Check catalog RAM ownership under load](docs/verification/v060-controls.md#catalog-and-mixed-rate-playback). CAT1 confirmed 831 retained tracks in the expected RAM during playback and after remount.
- [x] Compare [BAT1 readings while browsing and playing](docs/verification/v060-installed.md#digital-power-observations) on HW 1.0.0. Both USB transitions matched the operator’s observation of the Home power icon.
- [x] [Check USB detach and reconnect](docs/verification/v060-matrix.md#usb-power-transitions-during-playback) during playback and browsing. The list moved and the USB icon returned. The player stopped cleanly as designed on USB loss or reset.
- [x] [Remove and reinsert the SD card during playback](docs/verification/v060-nano.md#physical-sd-removal-and-same-boot-recovery) on one Nano. USB showed a stopped 96 kHz session and an explicit 44.1 kHz restart without rebooting. [Virtual Nano](docs/development/060-storage.md) also verified silent retirement and replacement-card playback.
- [x] [Verify same-boot queue retirement](docs/verification/v060-matrix.md#card-removal-during-flac) on da80e99. The OLED showed Card Removed. USB retained the stopped FLAC count through remount until an explicit WAV start.

### Player qualification

- [x] [Reach exact 96 kHz FLAC EOF](docs/verification/v060-installed.md#exact-96-khz-end-count) and observe automatic advance in a separate run on one Nano.
- [x] [Measure Stop, stacks and timing counters](docs/verification/v060-matrix.md#sd-playback) on MP3, WAV and FLAC. Back to observed phase 4 took 519–668 ms including host overhead.
- [x] [Verify Core B retirement, shared memory, clock changes and fault recovery under load](docs/development/060-core.md) in linked Virtual Nano. Physical timing remains a v0.9.0 gate.
- [ ] Extend the [standard headphone route](docs/firmware/hardware-player-build.md#playback-and-qualification-modes) tests to USB reset, cold starts, full albums and repeated restarts. Repeat mixed-rate transitions under load.
- [x] [Reach exact EOF under USB and library load](docs/verification/v060-matrix.md#sd-playback) on 45-second MP3, WAV and FLAC tracks. Reject three malformed headers and recover.
- [x] [Verify all seven lower MP3 rates](docs/verification/v060-matrix.md#sd-playback) in mono and stereo. All 14 tracks reached 288,000 output frames at 48 kHz.
- [x] [Verify DMA visibility, deadlines, retirement and safe halt](docs/development/060-dma.md) under simulated delays and faults. Continuous append stays disabled.
- [x] [Verify linked memory, Loader and both full slot images](docs/verification/v060-controls.md#candidate-and-installation) on integrated build `6ab93a0`. Repeat after firmware changes.

### Signal tools

- [x] [Retest sine tuning on battery](docs/verification/v060-controls.md#sine-tone). The operator saw complete digits and one step per click after [buffered refresh](docs/development/060-tearing.md) and [wheel sampling during audio generation](docs/development/060-capture.md).
- [x] [Run the 48 kHz sine tool twice](docs/verification/v060-installed.md#two-live-signal-tools-runs) with USB tuning edits, pause, resume and Stop.
- [x] [Run Live Signal Tools](docs/verification/v060-controls.md#sine-tone) for 139.88 credited seconds on battery. Physical controls and USB edits, pause and Stop passed. [Linked replay](docs/development/060-capture.md) covers digital fades. Earlier short counts remain unexplained.
- [x] [Check the timed shutdown flag and successful restart](docs/verification/v060-matrix.md#signal-tools) across consecutive runs. The codec sequence checks mute by register readback.
- [x] [Run sine](docs/verification/v060-installed.md#two-live-signal-tools-runs), [noise, sweep and Bench Test](docs/verification/v060-matrix.md#signal-tools) through early Stop and full restart. Capture status, timing and stacks.

### USB File and playback follow-up

- [x] [Restart with a three-second wheel hold](docs/verification/v060-installed.md#internal-settings-and-restart) after USB shutdown on HW 1.0.0. macOS observed re-enumeration and fresh uptime.
- [ ] Investigate the [dual-volume stall on aeb4e4a](docs/firmware/usb-modes.md#interrupted-file-session-on-aeb4e4a). Restoring 2976d76 allowed both FAT volumes to pass verification. Keep internal write batching disabled. [Cross-volume fault tests](docs/development/060-file.md) cover bounded errors. Check bounded error recovery on each volume and record available diagnostics before reset.
- [x] [Measure sustained transfers](docs/verification/v060-matrix.md#usb-file) at 480 Mb/s on the current card. Median file read 4.347 MB/s, write 1.854 MB/s including fsync, below the write target.
- [ ] Check CMD18/CMD25 completion, fault recovery, card removal and USB reset on hardware.
- [x] [Compare four-bit reads](docs/verification/v060-matrix.md#usb-file) with the prior one-bit baseline on this card. Median throughput rose from 2.190 to 4.347 MB/s across builds.

Provisional sustained SD transfer targets are 0.7–1.0 MB/s at Full-Speed, 1.5–2.5 MB/s at High-Speed with one-bit SD and 4–8 MB/s with four-bit SD. Report measured reads and writes separately.

## v0.7.0 — USB modes & cross-platform emulator parity

- [ ] Verify [USB DAC](docs/firmware/usb-modes.md) startup, packet pacing, drift and queue bounds on real hosts before sharing the PCM sink.
- [ ] Measure sustained transfers and check delayed internal media detection on Windows and Linux.
- [ ] Test sustained desktop playback on Windows and Linux and compare timing with measured Nano output.

## v0.8.0 — Large-card library & physical controls

### Library and controls

- [ ] Compare v0.5.0 and v0.5.1 with a first-time listener. Record wrong turns, time to first audio, recognition of the active song and version suffix, and asleep pause behavior. [Simulator comparison](docs/verification/interface-v051.md)
- [ ] Verify physical power and Loader gestures. Retest the rocker, wheel and WebHID during page loads and playback. Verify cursor restoration, track replacement and stable gain across wake and navigation.
- [ ] Check [Library and Now Playing](docs/development/music.md) timing and OLED health when a replacement display is available.
- [ ] Benchmark cold and repeat entry on large, deep and fragmented cards. Target a usable page within 1 second of mount and input feedback within 100 ms. Record first PCM, scan time and peak RAM.
- [ ] Confirm unrelated albums do not delay first play and find the same track by folder, artist and album. [Scan measurements](docs/history/phase5.md)
- [ ] Extend duplicate track hints across [catalog windows](docs/history/large-card.md#browsing-on-nano).
- [ ] Show partial indexing progress, discard stale results on remount and bound background reads against refill deadlines.
- [ ] Compare cold and repeat battery boots with the [persistent catalog](docs/development/0511-library.md) on large cards. Record time to first usable page and first PCM.
- [ ] Qualify [internal storage](docs/development/internal-storage.md#controller-and-boundaries) in Library → Files. The Nano opened the empty internal music listing and switched back to SD. Verify internal tracks and playback.

## v0.9.0 — Electrical & power qualification (RC)

Complete the following checks before release-candidate sign-off. The digital observations from v0.6.0 provide a baseline for independent measurements.

### Instrumented player and signal-tool checks

- [ ] Verify probe points, ground and voltage domain before connecting probes. Independently capture LRCK, BCLK and stereo data during repeated 88.2/96 kHz plays. Require correct frame order, positive timing margin and zero underruns. [Acceptance criteria](docs/firmware/audio-engine.md#ownership-and-acceptance)
- [ ] On HW 1.0.0, [validate timing and deadline counters independently](docs/verification/player-qualification.md#independent-timing-validation-for-v090), including a known missed deadline.
- [ ] Verify gapless transitions on HW 1.0.0 with a digital capture across track boundaries.
- [ ] Prove the SoC and DAC clocks before extending native output.
- [ ] Measure physical Stop latency and verify mute and queue retirement on SD removal against captured output.
- [ ] Qualify autonomous DMA on hardware before enabling continuous append. Verify visibility, publication deadlines, exact retirement and safe halt under delays and faults.
- [ ] Capture both channels for tones, noise, sweeps and the full [Bench Test](docs/development/bench.md). Compare with the simulator, verify fades, silence and automatic remute across restarts, and measure power limits.

### Storage and USB fixtures

- [ ] Check [interrupted settings writes](docs/development/0512-fat.md) with controlled power interruption and backed-up storage.
- [ ] Repeat sustained MP3, WAV and FLAC playback through exact EOF under browsing, SD and USB load on additional cards. Compare decoder, SD, reserve and stack measurements across cards.
- [ ] Capture the first failing storage command and USB reset on a shared timeline to resolve any remaining [dual-volume stall](docs/development/060-file.md).
- [ ] Characterize pulls, repeatable reset and error recovery across additional cards under four-bit write load.
- [ ] Time three fresh mounts on the same candidate at 12 Mb/s and compare against the baseline.
- [ ] Confirm 12 Mb/s Full-Speed fallback on hardware with the corrected threshold.
- [ ] Measure sustained reads and writes at both USB speeds on multiple cards. Compare with the [single-card results](docs/development/usb-width.md).
- [ ] Benchmark sustained four-bit SD reads against the one-bit path on multiple cards.

### Electrical and battery checks

- [ ] Confirm charging and full indications against independent current measurements on hardware.
- [ ] Validate the percentage estimate against measured discharge on hardware.
- [ ] Measure the [battery hold circuit](docs/firmware/power.md#battery-usb-and-power-hold), USB power paths and restart behavior to qualify the experimental cutoff.
- [ ] Exercise early release, USB removal and battery restart during the [restart gesture](docs/firmware/power.md) in Virtual Nano and on hardware.
- [ ] Verify physical power-off after successful shutdown. Measure rail collapse on battery, check behavior with USB attached and verify cold restart.
- [ ] Complete [electrical qualification](docs/verification/analog-evidence.md). Verify rails, channel mapping, isolation, gain, noise, distortion, clipping, DC, transients, idle current and temperature. Compare unloaded and dummy-load captures with stock and v0.2.5 on the same fixture.
- [ ] Measure current during playback, display timeout, standby and shutdown on HW 1.0.0.
- [ ] Validate [power management](docs/firmware/power.md) under load through charging, USB attach/detach and low-battery shutdown. Confirm the cutoff threshold and check for data loss.
- [ ] Run battery and USB endurance tests on the same build through repeated power cycles.

## v1.0.0 — Standalone Echo Nano HW 1.0.0 release

Complete the v0.9.0 release-candidate gates above before promoting the hardware image.

- [ ] Demonstrate battery cold boot, software and button Loader entry, failed-start recovery and verified slot restoration.
- [ ] Publish supported USB identity, compatibility, installation and [rollback instructions](docs/recovery.md) before physical distribution.

## Unscheduled

- [ ] Check all four [USB DAC errors](docs/development/056-usb-dac-errors.md) on the physical Nano OLED.

### Cache performance and RAM ownership

- [ ] Establish physical ownership of the [20 KiB reservation and 185 KiB SYSRAM0 gap](docs/development/057-memory.md) separately across cold boot, Loader return and recovery. Keep both out of the budget.
- [ ] Measure cache misses and SD reads on HW 1.0.0 for Files, Artists and Albums. Include Back after paging through a child folder.
- [ ] Compare first and repeat visits while idle and during FLAC playback. Record time to the first usable row, missed inputs, stale results and audio underruns.
- [ ] Verify a true battery cold start and fault recovery on hardware. [Standby, Loader resets and simulated crashes](docs/development/053-qualification.md) cover different conditions.
- [ ] Check card swaps, cold boot and USB File and DAC handoffs with cached listings. Confirm no stale entries survive a remount and the reserved RAM stays untouched.

### Nano interface checks from v0.5.2

- [ ] Check Home and Library for tearing and confirm [single-step row changes](docs/panel-bus.md) on the physical OLED.
- [ ] Check Too Sweet tags, Gracie Abrams grouping and scan latency on a large card. Exercise open, cancel, Back, pause, standby and wake.
- [ ] Check fast wheel turns during codec startup. The simulator covered a single detent after a track switch.
- [ ] Assess volume feel, list refresh and meter visibility. Measure playback continuity and power draw with meters active.

## Every release

Follow the [release checks](docs/releases.md). Verify archive checksums, desktop and browser boot, import and the OpenDAC.io player identity. Keep flashable `.candidate` slots, `--bench-gain` builds and bench receipts private until v1.0.0.

Keep production builds independent of [stock fixtures](docs/history/stock-options.md). Preserve headless [device and Loader access](docs/deploy.md), [codec regression tests](docs/verification/codec-comparison.md), [timed shutdown and fault lockouts](docs/history/shutdown-v02.md).

## Verified baseline

| Area | Evidence and scope |
| --- | --- |
| Diagnostics v0.5.15 | [Physical Nano tests](docs/verification/v0515-nano.md) covered FLAC, automatic advance, exact 96 kHz EOF, mixed rates, wake and a live tone. [Control latency](docs/development/0515-controls.md) remains simulator-only. |
| Menus v0.5.14 | [Host tests and Nano OLED captures](docs/development/oled-navigation.md#nano-menu-checks) verified menu boundaries, battery visibility, Settings labels and both storage highlights. |
| Player v0.5.13 | [Virtual Nano gapless transitions](docs/verification/gapless.md) passed. [Four-bit SD transfers and digital playback](docs/development/usb-width.md) passed on one Nano and card. Analog output remains unverified. |
| Settings v0.5.12 | [Virtual Nano cold boots](docs/development/0512-settings.md) verified Fixed, Last Used and Safe. The offline backup passed in-memory updates. |
| Library v0.5.11 | [Host cache tests and Nano measurements](docs/development/0511-library.md) cover incremental verification, cached browsing and manual rebuild. |
| Power v0.5.9 | [Shutdown and timers](docs/development/059-power.md) passed linked tests. The [USB badge](docs/development/059-badge.md) and [timer lists](docs/development/059-settings.md) were checked through the Nano display mirror. |
| Battery v0.5.8 | [OLED and gauge tests](docs/history/roadmap.md#v058--battery-and-charging-on-the-echo-nano) passed. [USB bench readings](docs/development/058-telemetry.md#automatic-gauge-on-hw-100) reproduced FULL. Capacity and charge termination remain unverified. |

[Earlier hardware, simulator and memory evidence](docs/history/roadmap.md#earlier-verification-evidence)
