# OpenDAC firmware roadmap

**Goal** — On Echo Nano HW 1.0.0, open Player from Home and play a track on battery without a Mac or a full-card scan. Keep signal tools and USB control available on the same device.

## How to update this roadmap

**All updates to the roadmap must happen on the `main` branch.**

1. **Plan** — Keep releases in version order, next first. Use `## vX.Y.Z — Outcome` and one `- [ ]` per testable result. Put work without a target under [Unscheduled](#unscheduled).
2. **Verify** — Include evidence in `docs/` with the feature commit. Once the feature lands on `main`, mark verified results `- [x]` here and link to the evidence. Track simulator, digital hardware and measured analog checks separately. Leave unverified checks open.
3. **Release** — Move open items to their next target or Unscheduled. Archive finished milestones [newest first](docs/history/roadmap.md). Update the [baseline](#verified-baseline) and [changelog](CHANGELOG.md).

## v0.5.13 — Gapless playback, USB restart, Settings and faster file transfers

### Implemented

- [x] [Gapless FLAC, WAV and MP3 playback](docs/verification/gapless.md) at matching output rates.
- [x] [Three-second USB-powered restart](docs/firmware/power.md) with a fresh wheel hold after shutdown.
- [x] [Settings screen tearing fix](docs/development/oled-navigation.md) using the same offscreen updates as Home.
- [x] [Full-size scrolling Rebuild Library title](docs/development/0511-settings.md).

### USB File performance

- [x] [Shared four-bit SD on 9e579d7](docs/development/usb-width.md#integrated-four-bit-sd-on-9e579d7) passed library browsing, digital playback and five File mounts on HW 1.0.0. Same-file median reads rose from 2.190 to 4.417 MB/s.
- [x] [Read-only internal trials](docs/firmware/usb-modes.md#internal-read-caps-and-return-timer-on-2f8381e) on 2f8381e returned automatically at all four caps. Median reads rose from 1.403 to 2.061 MB/s.
- [x] Reject [paired internal writes](docs/firmware/usb-modes.md#paired-internal-writes-on-783eec3) after a hardware stall. Both volumes passed read-only checks after restart.
- [x] Retain synchronous SD reads. [Cooperative overlap](docs/firmware/usb-modes.md#sd-read-overlap-on-c09bdc8) dropped median reads from 2.191 to 0.836 MB/s.
- [x] [Writable eight-sector reads on 9fa3a15](docs/firmware/usb-modes.md#writable-eight-sector-reads-on-9fa3a15) reached 2.010 MB/s internally (+43%). All six files matched twice after remount and all three sessions returned automatically. See the [performance plan](docs/development/usb-performance-plan.md).
- [x] [24 MHz single-sector internal bench](docs/firmware/usb-modes.md#internal-clock-bench-on-eb559f5) passed three mounts on eb559f5. SD read/write 2.209/1.547 MB/s, internal 1.330/0.354 MB/s.
- [x] [Repeated writes and internal counters](docs/firmware/usb-modes.md#automatic-return-and-internal-timing-on-69f6bd1) on 69f6bd1. Median internal write 0.461 MB/s. Busy waits reached 163 ms.
- [x] Verify automatic return after both writable disks eject on 69f6bd1 across three mounts. [File mode](docs/firmware/usb-modes.md) retains manual exit for hosts that omit an eject.
- [x] Exercise [internal SD simulation](docs/development/usb-sim.md) at 24 MHz through linked File replay and [four-bit SD negotiation](docs/development/usb-width.md) in register tests.
- [x] Confirm DAT1–DAT3 signaling with [four-bit hardware reads](docs/development/usb-width.md#isolated-hardware-diagnostic-on-596b04a) on one HW 1.0.0 unit and card. All three sectors matched at 24 MHz and after restoring one bit.
- [ ] Characterize pulls, repeatable reset and error recovery across additional cards under four-bit write load.
- [ ] Isolate the [dual-volume stall on aeb4e4a](docs/firmware/usb-modes.md#interrupted-file-session-on-aeb4e4a). Restoring 2976d76 allowed both FAT volumes to pass verification. Internal batching remains disabled.
- [x] [32-sector SD bench](docs/firmware/usb-modes.md#removable-sd-bench-on-b6794dc) passed three mounts on b6794dc. SD read/write 2.213/1.416 MB/s with both mounted and 2.208/1.575 MB/s after internal eject.

- [x] Implement [File-only High-Speed negotiation](docs/development/0513-hs.md), sector OUT arms, two transfer banks and [two-sector SD commands](docs/development/0513-sd.md). Host tests cover packet sizing, reset, completion, removal and faults.
- [x] [HW 1.0.0 baseline](docs/firmware/usb-modes.md#v0513-transfer-measurements) over three File sessions. SD read/write 0.442/0.200 MB/s, internal 0.398/0.184 MB/s. Both files matched twice after eject.
- [x] Time three fresh File sessions at 480 Mb/s. SD mounted in 8.95–9.03 s and internal in 27.79–28.80 s. Both ejected normally each time.
- [ ] Time three fresh mounts on the same candidate at 12 Mb/s and compare against the baseline.
- [x] [Control and DAC digital checks](docs/firmware/usb-modes.md#first-v0513-candidates) on c2eae53. Measured fixed RX capacity of 147 words and updated the File threshold.
- [x] [480 Mb/s on HW 1.0.0](docs/firmware/usb-modes.md#high-speed-bench-on-1b078a1) with 1b078a1. SD read/write 1.319/0.504 MB/s, internal 0.900/0.340 MB/s.
- [x] Verify [eight-sector SD batches](docs/development/0513-sd.md#verification) and [File storage counters](docs/development/0513-hs.md#file-storage-timing) in host tests and linked replay on 2976d76.
- [x] [Eight-sector hardware bench](docs/firmware/usb-modes.md#eight-sector-bench-on-2976d76) on 2976d76. SD read/write 1.977/1.267 MB/s, internal 0.895/0.421 MB/s. SD averaged 7.96 sectors per write.
- [ ] Confirm 12 Mb/s Full-Speed fallback on hardware with the corrected threshold.
- [ ] Measure sustained throughput at both USB speeds.
- [ ] Check CMD18/CMD25 completion, fault recovery, card removal and USB reset on hardware.
- [ ] Benchmark sustained four-bit SD reads against the one-bit path on multiple cards.
- [x] Retain the [24-second internal mount delay](docs/firmware/usb-modes.md#file-transfer-timing) for cards over 64 GiB. Three automatic dual mounts passed at High-Speed. Shorter delays remain untested.
- [x] Verify 8 MiB SHA-256 checksums on both volumes after eject and reconnect at 480 Mb/s.

Provisional sustained SD transfer targets are 0.7–1.0 MB/s at Full-Speed, 1.5–2.5 MB/s at High-Speed with one-bit SD and 4–8 MB/s with four-bit SD. Report measured reads and writes separately.

## v0.6.0 — Digital player & signal-tool qualification on HW 1.0.0

### Next hardware check

- [ ] Verify [eMMC settings](docs/development/0512-settings.md) on backed-up HW 1.0.0 across idle saves, shutdown, USB File and cold boots with no SD card. Check interrupted writes separately.

- [ ] Check catalog RAM ownership under load, playback continuity and remount behavior on HW 1.0.0.

- [ ] On HW 1.0.0, compare [digital readings and OLED transitions](docs/development/059-power.md#hardware-baseline) during browsing, playback and USB attach/detach.
- [ ] Remove the SD card during playback on the Nano, reinsert it and restart playback without rebooting. Verify mute, queue cleanup and recovery through USB. Keep headphones and speakers disconnected pending [electrical qualification](docs/verification/analog-evidence.md).

### Player qualification

- [x] Verify [gapless FLAC, WAV and MP3 transitions](docs/verification/gapless.md) at matching output rates in Virtual Nano.
- [ ] Verify gapless transitions on HW 1.0.0 with a digital capture across track boundaries.

- [x] Verify [OLED navigation while playing and paused](docs/development/oled-navigation.md) in Virtual Nano. Both FLAC wheel steps took at most 145 ms with zero reported underruns.

- [ ] Measure decoder and SD latency, minimum audio reserve, both stacks and Stop latency.
- [ ] Verify Core B retirement, shared memory ownership, clock changes and fault recovery under load. [Memory budget](docs/history/player-budget.md)
- [ ] Verify probe points, ground and voltage domain before connecting probes. Independently capture LRCK, BCLK and stereo data during repeated 88.2/96 kHz plays. Require correct frame order, positive timing margin and zero underruns. [Acceptance criteria](docs/firmware/audio-engine.md#ownership-and-acceptance)
- [ ] Extend the [standard headphone route](docs/firmware/hardware-player-build.md#playback-and-qualification-modes) tests to USB reset, cold starts, full albums, mixed-rate changes and repeated restarts.
- [ ] Verify sustained MP3, WAV and FLAC through exact EOF under SD, browsing and USB load. Include corrupt media and additional cards.
- [ ] Verify lower-rate [MP3 conversion](docs/firmware/hardware-player-build.md#playback-and-qualification-modes) across the supported rates and channels.
- [ ] Prove the SoC and DAC clocks before extending native output.
- [ ] Qualify autonomous DMA before enabling continuous append. Prove visibility, publication deadlines, exact retirement and safe halt under delays and faults.
- [ ] Repeat linked memory, Loader and candidate identity checks after integration. [Finite chains and IRQ handoff](docs/firmware/audio-engine.md#remaining-qualification)

### Signal tools

- [ ] Qualify [Live Signal Tools](docs/firmware/live-tools.md) on HW 1.0.0. Verify sustained battery playback, physical input, remote edits, fades, pause and Stop under load.
- [ ] Check silence, automatic remute and restart across consecutive runs. [Earlier streaming tests](docs/firmware/stream.md)
- [ ] Compare both channels against the simulator for tones, noise, sweeps and the full [Bench Test](docs/development/bench.md). Verify early Stop and record timing, memory and power limits.

## v0.7.0 — USB modes & cross-platform emulator parity

- [ ] Verify [USB DAC](docs/firmware/usb-modes.md) startup, packet pacing, drift and queue bounds on real hosts before sharing the PCM sink.
- [x] Verify [dual writable USB File mounts](docs/firmware/usb-modes.md#nano-bench-results) on the Nano and macOS. Both volumes mounted automatically twice, passed checksum checks across eject and remount, and ejected with a steady display.
- [ ] Measure sustained transfers and check delayed internal media detection on Windows and Linux.
- [ ] Test sustained desktop playback on Windows and Linux and compare timing with measured Nano output.

## v0.8.0 — Large-card library & physical controls

### Library and controls

- [x] Verify [persistent browsing, Settings playback and wheel holds](docs/development/music.md#now-playing) in Virtual Nano. Physical power and Loader gestures remain unqualified.

- [ ] Compare v0.5.0 and v0.5.1 with a first-time listener. Record wrong turns, time to first audio, recognition of the active song and version suffix, and asleep pause behavior. [Simulator comparison](docs/verification/interface-v051.md)
- [ ] Retest the rocker, wheel and WebHID during page loads and playback. Verify cursor restoration, track replacement and stable gain across wake and navigation.
- [ ] Check [Library and Now Playing](docs/development/music.md) timing and OLED health when a replacement display is available.
- [ ] Benchmark cold and repeat entry on large, deep and fragmented cards. Target a usable page within 1 second of mount and input feedback within 100 ms. Record first PCM, scan time and peak RAM.
- [ ] Confirm unrelated albums do not delay first play and find the same track by folder, artist and album. [Scan measurements](docs/history/phase5.md)
- [ ] Extend duplicate track hints across [catalog windows](docs/history/large-card.md#browsing-on-nano).
- [ ] Show partial indexing progress, discard stale results on remount and bound background reads against refill deadlines.
- [ ] Measure whether repeat boots warrant a cache.
- [ ] Qualify [internal storage](docs/development/internal-storage.md#controller-and-boundaries) in Library → Files. The Nano opened the empty internal music listing and switched back to SD. Verify internal tracks and playback.

## v0.9.0 — Electrical & power qualification (RC)

Complete the outstanding hardware checks through v0.8.0 before running final analog and battery qualification.

- [ ] Confirm charging and full indications against independent current measurements on hardware.
- [ ] Validate the percentage estimate against measured discharge on hardware.
- [ ] Measure the [battery hold circuit](docs/firmware/power.md#battery-usb-and-power-hold), USB power paths and restart behavior to qualify the experimental cutoff.
- [ ] Verify the [three-second USB restart](docs/firmware/power.md) after shutdown in Virtual Nano and on HW 1.0.0. Check early release, USB removal and battery restart.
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
| Settings v0.5.12 | [Virtual Nano cold boots](docs/development/0512-settings.md) verified Fixed, Last Used and Safe. The offline backup passed in-memory updates. |
| Library v0.5.11 | [Host cache tests and Nano measurements](docs/development/0511-library.md) cover incremental verification, cached browsing and manual rebuild. |
| Power v0.5.9 | [Shutdown and timers](docs/development/059-power.md) passed linked tests. The [USB badge](docs/development/059-badge.md) and [timer lists](docs/development/059-settings.md) were checked through the Nano display mirror. |
| Battery v0.5.8 | [OLED and gauge tests](docs/history/roadmap.md#v058--battery-and-charging-on-the-echo-nano) passed. [USB bench readings](docs/development/058-telemetry.md#automatic-gauge-on-hw-100) reproduced FULL. Capacity and charge termination remain unverified. |
| Player layout | [224 KiB image and 220 KiB mirror](docs/firmware/memory-map.md) passed [unloaded digital playback and rollback](docs/development/rx224.md) on one Nano. Battery cold boot and early-crash recovery remain open. |
| Memory v0.5.7 | [Local build](docs/development/057-memory.md) recovered 480 bytes before the startup page. [Linked handoffs](docs/development/057-lifetimes.md) passed. That release retained its original mirror. |
| Library heading | [Host tests](docs/development/music.md#waiting-for-storage) verify both preview paths restore the heading on click during a pending read. Physical OLED check pending. |
| Unified player v0.5.0 | [Desktop and staged web playback](docs/simulator/virtual-nano-dual-core.md#local-timing-checks) use the same 192 KiB IRQ player image as the Nano. The emulator models WFI sleep, loop/delay fusion, and bit-banged GPIO0 OLED I²C with zero audio underruns. |
| Library | [Read-only FAT32 paging and early play](docs/firmware/board-library.md#browser-and-playback-limits), [single-row navigation](docs/history/top-button-navigation.md), [bounded WAV tags](src/metadata/tests.rs) and [artist, album and track ordering](board/src/library/player/compact.rs) work within [catalog limits](docs/history/large-card.md). |
| Playback | [Core B decodes FLAC and MP3, Core A feeds WAV](docs/history/engine-verification.md). Linked tests cover [PCM and EOF](sim/tests/dual_core.rs), [album advance, Stop and card recovery](sim/tests/nano_endurance.rs). |
| USB DAC v0.5.6 | [Four error frames](docs/development/056-usb-dac-errors.md) and [timeout recovery](docs/firmware/usb-modes.md#dac-error-recovery) passed in simulation. [Simulator frames](docs/development/055-ui.md) and [linked USB replay](docs/development/055-audio.md) cover controls, meters and digital output. Physical host compatibility and analog output remain open. |
| Nano hardware | The [v0.5.6 unloaded retest](docs/verification/v056-nano.md) reached 96 kHz EOF on the affected Nano without underruns or cleanup errors. Earlier builds passed [sustained SD playback](docs/firmware/player-stop.md#sustained-sd-playback-result) and [repeated digital 88.2/96 kHz EOF and restart](docs/firmware/audio-engine.md#same-boot-hardware-results). [v0.2.7 fixed unmute](docs/firmware/hardware-player-build.md#v027-unmute-timing) and passed short 96 kHz starts and Stops. The [unloaded v0.4.0 playback check](docs/verification/v040-nano.md) passed on HW 1.0.0. |
| Signal tools | [Muted waveform, edit and pause tests](docs/firmware/stream.md) passed on hardware. The [unloaded two-channel gain sweep](docs/verification/measure-tone.md#unloaded-full-scale-pcm-results) used a private bench image. |
