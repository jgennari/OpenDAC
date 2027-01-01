# OpenDAC firmware roadmap

**Goal** — On Echo Nano HW 1.0.0, open Player from Home and play a track on battery without a Mac or a full-card scan. Keep signal tools and USB control available on the same device.

## How to update this roadmap

**All updates to the roadmap must happen on the `main` branch.**

1. **Plan** — Keep releases in version order, next first. Use `## vX.Y.Z — Outcome` and one `- [ ]` per testable result. Put work without a target under [Unscheduled](#unscheduled).
2. **Verify** — Include evidence in `docs/` with the feature commit. Once the feature lands on `main`, mark verified results `- [x]` here and link to the evidence. Track simulator, digital hardware and measured analog checks separately. Leave unverified checks open.
3. **Release** — Move open items to their next target or Unscheduled. Archive finished milestones [newest first](docs/history/roadmap.md). Update the [baseline](#verified-baseline) and [changelog](CHANGELOG.md).

## v0.7.4 — Equalizer in Settings

- [x] Restore the four Home cards. In Virtual Nano, open [Settings → Equalizer](README.md#local-playback-eq) and verify Back restores the same Settings card.

## v0.7.3 — Ten-band parametric EQ for local playback

See the [PEQ plan](docs/development/073-peq.md) and [build, simulator and Nano results](docs/verification/v073-peq.md). Start with EQ off. Keep music playing through edits and preserve the listener’s volume limit.

- [x] Fit ten stereo filters in the paired build on both release toolchains. Publish memory and refill margins by playback rate.
- [x] Match reference PCM and response curves for Peak, Low Shelf and High Shelf. Verify transparent bypass, preamp, Auto headroom and safe dry/wet transitions.
- [x] Load built-ins and validated internal or SD profiles. Recover the last saved user copy after interrupted writes without activating a substitute.
- [x] In Virtual Nano, apply a preset, open all ten inspectors by list and graph, edit, compare, undo and save. Check Player and USB status.
- [x] Verify gain edits for all ten slots in Virtual Nano, including distinct values after reopening slots 02–10.
- [x] On Nano, verify ten-band SD playback at 44.1 kHz through edits and empty EQ rescans. Record deadlines, underflows and stack use.
- [x] On Nano, rescan populated SD pages, apply an import, edit, compare and undo at 96 kHz. Check cut-only clipping against a host reference.
- [ ] Repeat player qualification with a healthy OLED. The current unit fails the display health check.
- [ ] Measure analog response, levels and switching transients on a bench load, including bypass, faults, rate changes and restart.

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

- [ ] Repeat physical USB DAC startup, pacing, drift and queue checks on Windows and Linux before sharing the PCM sink.
- [ ] Measure sustained USB File transfers and delayed internal media detection on Windows and Linux.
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

- [ ] Repeat split qualification with a healthy OLED. Verify battery cold boot, unplugged playback, catalog reuse and early failure recovery.
- [ ] Check the [20 KiB reservation, catalog boundaries and 48 KiB Loader region](docs/firmware/memory-map.md#core-a-working-memory) across cold boot, Loader return and recovery. Keep unqualified ranges out of the budget.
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
| Firmware v0.7.1 | [Split-only player](docs/verification/split-nano.md#v071-split-only-installation) verified locally and installed on the dev Nano. Cold boot and analog output remain open. |
| USB and desktop v0.7.0 | [Mac USB and three-platform desktop checks](docs/verification/v070-matrix.md) covered SD file integrity, two DAC endurance runs and a separate active exit on revised firmware. Physical Windows and Linux USB checks remain open for v0.9.0. |
| Digital player v0.6.0 | [Nano controls and File recovery](docs/verification/v060-controls.md), [playback matrix](docs/verification/v060-matrix.md) and [linked fault tests](docs/development/060-core.md) passed within the [archived scope](docs/history/roadmap.md#v060--digital-player--signal-tool-qualification-on-hw-100). Electrical and multi-card checks remain open for v0.9.0. |
| Diagnostics v0.5.15 | [Physical Nano tests](docs/verification/v0515-nano.md) covered FLAC, automatic advance, exact 96 kHz EOF, mixed rates, wake and a live tone. [Control latency](docs/development/0515-controls.md) remains simulator-only. |
| Menus v0.5.14 | [Host tests and Nano OLED captures](docs/development/oled-navigation.md#nano-menu-checks) verified menu boundaries, battery visibility, Settings labels and both storage highlights. |
| Player v0.5.13 | [Virtual Nano gapless transitions](docs/verification/gapless.md) passed. [Four-bit SD transfers and digital playback](docs/development/usb-width.md) passed on one Nano and card. Analog output remains unverified. |
| Settings v0.5.12 | [Virtual Nano cold boots](docs/development/0512-settings.md) verified Fixed, Last Used and Safe. The offline backup passed in-memory updates. |
| Library v0.5.11 | [Host cache tests and Nano measurements](docs/development/0511-library.md) cover incremental verification, cached browsing and manual rebuild. |
| Power v0.5.9 | [Shutdown and timers](docs/development/059-power.md) passed linked tests. The [USB badge](docs/development/059-badge.md) and [timer lists](docs/development/059-settings.md) were checked through the Nano display mirror. |
| Battery v0.5.8 | [OLED and gauge tests](docs/history/roadmap.md#v058--battery-and-charging-on-the-echo-nano) passed. [USB bench readings](docs/development/058-telemetry.md#automatic-gauge-on-hw-100) reproduced FULL. Capacity and charge termination remain unverified. |

[Earlier hardware, simulator and memory evidence](docs/history/roadmap.md#earlier-verification-evidence)
