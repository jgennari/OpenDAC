# Completed roadmap milestones

[GitHub Issues](https://github.com/jgennari/OpenDAC/issues) · [Milestones](https://github.com/jgennari/OpenDAC/milestones) · [Release notes](../../CHANGELOG.md)

This archive records completed checks and the scope of their evidence. Build limits and procedures may have changed since these releases.

## Verified baseline

| Area | Evidence and scope |
| --- | --- |
| Firmware v0.7.1 | [Split-only player](../verification/split-nano.md#v071-split-only-installation) verified locally and installed on the dev Nano. After USB reset, the installed player reported split startup proof and DAC ID. Playback verification for that installation used Virtual Nano. |
| USB and desktop v0.7.0 | [Mac USB and three-platform desktop checks](../verification/v070-matrix.md) covered SD file integrity, two DAC endurance runs and a separate active exit on revised firmware. |
| Digital player v0.6.0 | [Nano controls and File recovery](../verification/v060-controls.md), [playback matrix](../verification/v060-matrix.md) and [linked fault tests](../development/060-core.md) passed within the [archived scope](#v060--digital-player--signal-tool-qualification-on-hw-100). |
| Diagnostics v0.5.15 | [Physical Nano tests](../verification/v0515-nano.md) covered FLAC, automatic advance, exact 96 kHz EOF, mixed rates, wake and a live tone. [Control latency](../development/0515-controls.md) remains simulator-only. |
| Menus v0.5.14 | [Host tests and Nano OLED captures](../development/oled-navigation.md#nano-menu-checks) verified menu boundaries, battery visibility, Settings labels and both storage highlights. |
| Player v0.5.13 | [Virtual Nano gapless transitions](../verification/gapless.md) passed. [Four-bit SD transfers and digital playback](../development/usb-width.md) passed on one Nano and card. |
| Settings v0.5.12 | [Virtual Nano cold boots](../development/0512-settings.md) verified Fixed, Last Used and Safe. The offline backup passed in-memory updates. |
| Library v0.5.11 | [Host cache tests and Nano measurements](../development/0511-library.md) cover incremental verification, cached browsing and manual rebuild. |
| Power v0.5.9 | [Shutdown and timers](../development/059-power.md) passed linked tests. The [USB badge](../development/059-badge.md) and [timer lists](../development/059-settings.md) were checked through the Nano display mirror. |
| Battery v0.5.8 | [OLED and gauge tests](#v058--battery-and-charging-on-the-echo-nano) passed. [USB bench readings](../development/058-telemetry.md#automatic-gauge-on-hw-100) reproduced FULL. |

[Earlier hardware, simulator and memory evidence](#earlier-verification-evidence)

## v0.7.4 — Equalizer in Settings

- [x] Restored the four Home cards. In Virtual Nano, opening [Settings → Equalizer](../../README.md#local-playback-eq) and going Back restored the same Settings card. [Release notes](../../CHANGELOG.md#v074)

## v0.7.3 — Ten-band parametric EQ for local playback

See the [PEQ plan](../development/073-peq.md) and [build, simulator and Nano results](../verification/v073-peq.md). EQ defaulted to Off and supported edits during playback within the saved volume limit.

- [x] Fit ten stereo filters in the paired build on both release toolchains and recorded memory and refill margins by playback rate.
- [x] Matched reference PCM and response curves for Peak, Low Shelf and High Shelf. Verified transparent bypass, preamp, Auto headroom and dry/wet transitions.
- [x] Loaded built-ins and validated internal or SD profiles. Verified recovery of the last saved user copy after interrupted writes.
- [x] In Virtual Nano, applied a preset, opened all ten inspectors by list and graph, edited, compared, undid and saved. Checked Player and USB status.
- [x] Verified gain edits for all ten slots in Virtual Nano, including distinct values after reopening slots 02–10.
- [x] On one Nano, observed ten-band SD playback at 44.1 kHz through edits and empty EQ rescans. Recorded deadlines, underflows and stack use. The first capture failed the OLED health check.
- [x] On one Nano, rescanned populated SD pages, applied an import, edited, compared and undid at 96 kHz. Checked cut-only clipping against a host reference.

## v0.7.1 — Firmware size and split decoder

- [x] Recover 4,024 bytes above the unified reserve with [matching pinned player bytes](../development/opt-player.md) on macOS and Linux.
- [x] Verify [96 KiB of extra payload and 48 KiB of relocated code](../development/cap-hardware.md) on one Nano.
- [x] Verify [40,652 usable Core A bytes](../development/split-board.md#integrated-measurements), paired Loader replay and simulated playback.
- [x] Observe [physical MP3 and FLAC frame counts](../verification/split-nano.md) before and after a forced battery restart and verify rollback. OLED health failed.

## Completed checks across milestones

These results cover individual checks from the v0.6.0–v0.8.0 plans.

- [x] Verify [gapless FLAC, WAV and MP3 transitions](../verification/gapless.md) at matching output rates in Virtual Nano.
- [x] Verify [OLED navigation while playing and paused](../development/oled-navigation.md) in Virtual Nano. Both FLAC wheel steps took at most 145 ms with zero reported underruns.
- [x] Verify [dual writable USB File mounts](../firmware/usb-modes.md#nano-bench-results) on the Nano and macOS. Both volumes mounted automatically twice, passed checksum checks across eject and remount, and ejected with a steady display.
- [x] Verify [persistent browsing, Settings playback and wheel holds](../development/music.md#now-playing) in Virtual Nano.

## v0.7.0 — USB modes & cross-platform emulator parity

- [x] Measure [USB DAC startup, average packet pacing, drift correction and queue bounds](../verification/v070-matrix.md#first-dac-endurance-attempt) on a physical Mac.
- [x] Verify [30-minute Mac DAC endurance](../verification/v070-matrix.md#timing-comparison-and-dac-repeat) from two retained snapshots with zero underruns or overflows. Both timed reports missed the Control deadline.
- [x] Verify [Play exit during active streaming](../verification/v070-matrix.md#active-dac-exit-on-macos) on the fixed Nano. Control returned in 40.542 s including operator time, with zero overflows or underruns.
- [x] Measure [sustained SD transfers and delayed internal detection](../verification/v070-matrix.md#usb-file-repeat) on macOS. Verify file integrity and automatic cleanup.
- [x] Test [desktop callback playback](../verification/v070-matrix.md#desktop-verification-on-2026-12-30) on macOS, Windows and Linux and [compare timing with Nano counters](../verification/v070-matrix.md#timing-comparison-and-dac-repeat).

## v0.6.0 — Digital player & signal-tool qualification on HW 1.0.0

The [installed candidate](../verification/v060-controls.md#recovery-on-deb193c) recovered after protected SD removal and played the mixed-rate album again. Testing used one Nano, one SD card, macOS and Virtual Nano. See [completed checks](#completed-checks-across-milestones).

### Timing validation in Virtual Nano

- [x] Reproduce [one missed deadline in Virtual Nano](../development/060-deadline.md). A 60 ms foreground stall drained the FIFO and registered one miss. A DMA bus error registered zero. [Recovery](../development/060-recovery.md) muted and retired output, then restarted from frame zero with a clear counter.

### Settings, catalog and power

- [x] [Verify settings on internal storage](../verification/v060-installed.md#internal-settings-and-restart) without SD across shutdown, battery restart and USB File. The restored 30-second timeout matched the checked record.
- [x] [Isolate two idle settings saves](../verification/v060-controls.md#idle-settings) on hardware. The forced count stayed zero. [Linked replay](../development/060-idle.md) covered interrupted creation, update and retry.
- [x] [Check catalog RAM ownership under load](../verification/v060-controls.md#catalog-and-mixed-rate-playback). CAT1 confirmed 831 retained tracks in the expected RAM during playback and after remount.
- [x] Compare [BAT1 readings while browsing and playing](../verification/v060-installed.md#digital-power-observations) on HW 1.0.0. Both USB transitions matched the operator’s observation of the Home power icon.
- [x] [Check USB detach and reconnect](../verification/v060-matrix.md#usb-power-transitions-during-playback) during playback and browsing. The list moved and the USB icon returned. The player stopped cleanly as designed on USB loss or reset.
- [x] [Remove and reinsert the SD card during playback](../verification/v060-nano.md#physical-sd-removal-and-same-boot-recovery) on one Nano. USB showed a stopped 96 kHz session and an explicit 44.1 kHz restart without rebooting. [Virtual Nano](../development/060-storage.md) also verified silent retirement and replacement-card playback.
- [x] [Verify same-boot queue retirement](../verification/v060-matrix.md#card-removal-during-flac) on da80e99. The OLED showed Card Removed. USB retained the stopped FLAC count through remount until an explicit WAV start.

### Player qualification

- [x] [Reach exact 96 kHz FLAC EOF](../verification/v060-installed.md#exact-96-khz-end-count) and observe automatic advance in a separate run on one Nano.
- [x] [Measure Stop, stacks and timing counters](../verification/v060-matrix.md#sd-playback) on MP3, WAV and FLAC. Back to observed phase 4 took 519–668 ms including host overhead.
- [x] [Verify Core B retirement, shared memory, clock changes and fault recovery under load](../development/060-core.md) in linked Virtual Nano.
- [x] [Exercise the standard headphone route](../verification/v060-controls.md#battery-restart-and-repeated-starts) with an empty jack across restart, three explicit FLAC starts and [mixed-rate albums before and after USB recovery](../verification/v060-controls.md#recovery-on-deb193c).
- [x] [Reach exact EOF under USB and library load](../verification/v060-matrix.md#sd-playback) on 45-second MP3, WAV and FLAC tracks. Reject three malformed headers and recover.
- [x] [Verify all seven lower MP3 rates](../verification/v060-matrix.md#sd-playback) in mono and stereo. All 14 tracks reached 288,000 output frames at 48 kHz.
- [x] [Verify DMA visibility, deadlines, retirement and safe halt](../development/060-dma.md) under simulated delays and faults. Continuous append stays disabled.
- [x] [Verify linked memory, Loader and both full slot images](../verification/v060-controls.md#candidate-and-installation) on `6ab93a0` and [`deb193c`](../verification/v060-controls.md#recovery-on-deb193c).

### Signal tools

- [x] [Retest sine tuning on battery](../verification/v060-controls.md#sine-tone). The operator saw complete digits and one step per click after [buffered refresh](../development/060-tearing.md) and [wheel sampling during audio generation](../development/060-capture.md).
- [x] [Run the 48 kHz sine tool twice](../verification/v060-installed.md#two-live-signal-tools-runs) with USB tuning edits, pause, resume and Stop.
- [x] [Run Live Signal Tools](../verification/v060-controls.md#sine-tone) for 139.88 credited seconds on battery. Physical controls and USB edits, pause and Stop passed. [Linked replay](../development/060-capture.md) covers digital fades. Earlier short counts remain unexplained.
- [x] [Check the timed shutdown flag and successful restart](../verification/v060-matrix.md#signal-tools) across consecutive runs. The codec sequence checks mute by register readback.
- [x] [Run sine](../verification/v060-installed.md#two-live-signal-tools-runs), [noise, sweep and Bench Test](../verification/v060-matrix.md#signal-tools) through early Stop and full restart. Capture status, timing and stacks.

### USB File and playback

- [x] [Restart with a three-second wheel hold](../verification/v060-installed.md#internal-settings-and-restart) after USB shutdown on HW 1.0.0. macOS observed re-enumeration and fresh uptime.
- [x] [Investigate the dual-volume stall](../development/060-file.md). Keep internal writes single-sector. Linked faults isolated each disk. [Physical SD loss](../verification/v060-controls.md#recovery-on-deb193c) preserved internal reads and returned to Control after eject with IO01 intact.
- [x] [Measure sustained transfers](../verification/v060-matrix.md#usb-file) at 480 Mb/s on the current card. Median file read 4.347 MB/s, write 1.854 MB/s including fsync, below the write target.
- [x] [Check multiblock reads and writes, SD loss and USB reset observations](../verification/v060-controls.md#recovery-on-deb193c) on one Nano. Read-only recovery passed and all 27 files matched before cleanup.
- [x] [Compare four-bit reads](../verification/v060-matrix.md#usb-file) with the prior one-bit baseline on this card. Median throughput rose from 2.190 to 4.347 MB/s across builds.

## v0.5.15 — Nano player diagnostics

- [x] Record and [replay USB Control captures](../verification/player-qualification.md) with private JSON and Markdown reports.
- [x] Benchmark [control latency](../development/0515-controls.md) in Virtual Nano.
- [x] Observe [PRF1 counters at 44.1 and 96 kHz, exact 96 kHz EOF, mixed-rate switching and sine controls](../verification/v0515-nano.md) on one physical Nano.

## v0.5.14 — Menu navigation and readability

- [x] Verify [rounded Files highlights](../development/oled-navigation.md#files-storage-selector) for both storage choices in host tests.
- [x] Check [Settings titles and scrolling](../development/059-settings.md) in host framebuffer tests.
- [x] Verify [battery icon pixels](../development/059-badge.md) across menus and editors in host tests.
- [x] Check [Home, Tools and Settings boundaries](../development/oled-navigation.md#menu-boundaries) with wheel and rocker input in host tests.
- [x] Confirm the [menu changes on one Nano](../development/oled-navigation.md#nano-menu-checks) through USB Control.

## v0.5.13 — Gapless playback, USB restart, Settings and faster file transfers

### Implemented

- [x] [Gapless FLAC, WAV and MP3 playback](../verification/gapless.md) at matching output rates.
- [x] [Three-second USB-powered restart](../firmware/power.md) with a fresh wheel hold after shutdown.
- [x] [Settings screen tearing fix](../development/oled-navigation.md) using the same offscreen updates as Home.
- [x] [Full-size scrolling Rebuild Library title](../development/0511-settings.md).

### USB File performance

- [x] [Shared four-bit SD on 9e579d7](../development/usb-width.md#integrated-four-bit-sd-on-9e579d7) passed library browsing, digital playback and five File mounts on HW 1.0.0. Same-file median reads rose from 2.190 to 4.417 MB/s.
- [x] [Read-only internal trials](../firmware/usb-modes.md#internal-read-caps-and-return-timer-on-2f8381e) on 2f8381e returned automatically at all four caps. Median reads rose from 1.403 to 2.061 MB/s.
- [x] Reject [paired internal writes](../firmware/usb-modes.md#paired-internal-writes-on-783eec3) after a hardware stall. Both volumes passed read-only checks after restart.
- [x] Retain synchronous SD reads. [Cooperative overlap](../firmware/usb-modes.md#sd-read-overlap-on-c09bdc8) dropped median reads from 2.191 to 0.836 MB/s.
- [x] [Writable eight-sector reads on 9fa3a15](../firmware/usb-modes.md#writable-eight-sector-reads-on-9fa3a15) reached 2.010 MB/s internally (+43%). All six files matched twice after remount and all three sessions returned automatically. See the [performance plan](../development/usb-performance-plan.md).
- [x] [24 MHz single-sector internal bench](../firmware/usb-modes.md#internal-clock-bench-on-eb559f5) passed three mounts on eb559f5. SD read/write 2.209/1.547 MB/s, internal 1.330/0.354 MB/s.
- [x] [Repeated writes and internal counters](../firmware/usb-modes.md#automatic-return-and-internal-timing-on-69f6bd1) on 69f6bd1. Median internal write 0.461 MB/s. Busy waits reached 163 ms.
- [x] Verify automatic return after both writable disks eject on 69f6bd1 across three mounts. [File mode](../firmware/usb-modes.md) retains manual exit for hosts that omit an eject.
- [x] Exercise [internal SD simulation](../development/usb-sim.md) at 24 MHz through linked File replay and [four-bit SD negotiation](../development/usb-width.md) in register tests.
- [x] Confirm DAT1–DAT3 signaling with [four-bit hardware reads](../development/usb-width.md#isolated-hardware-diagnostic-on-596b04a) on one HW 1.0.0 unit and card. All three sectors matched at 24 MHz and after restoring one bit.
- [x] [32-sector SD bench](../firmware/usb-modes.md#removable-sd-bench-on-b6794dc) passed three mounts on b6794dc. SD read/write 2.213/1.416 MB/s with both mounted and 2.208/1.575 MB/s after internal eject.

- [x] Implement [File-only High-Speed negotiation](../development/0513-hs.md), sector OUT arms, two transfer banks and [two-sector SD commands](../development/0513-sd.md). Host tests cover packet sizing, reset, completion, removal and faults.
- [x] [HW 1.0.0 baseline](../firmware/usb-modes.md#v0513-transfer-measurements) over three File sessions. SD read/write 0.442/0.200 MB/s, internal 0.398/0.184 MB/s. Both files matched twice after eject.
- [x] Time three fresh File sessions at 480 Mb/s. SD mounted in 8.95–9.03 s and internal in 27.79–28.80 s. Both ejected normally each time.
- [x] [Control and DAC digital checks](../firmware/usb-modes.md#first-v0513-candidates) on c2eae53. Measured fixed RX capacity of 147 words and updated the File threshold.
- [x] [480 Mb/s on HW 1.0.0](../firmware/usb-modes.md#high-speed-bench-on-1b078a1) with 1b078a1. SD read/write 1.319/0.504 MB/s, internal 0.900/0.340 MB/s.
- [x] Verify [eight-sector SD batches](../development/0513-sd.md#verification) and [File storage counters](../development/0513-hs.md#file-storage-timing) in host tests and linked replay on 2976d76.
- [x] [Eight-sector hardware bench](../firmware/usb-modes.md#eight-sector-bench-on-2976d76) on 2976d76. SD read/write 1.977/1.267 MB/s, internal 0.895/0.421 MB/s. SD averaged 7.96 sectors per write.
- [x] Retain the [24-second internal mount delay](../firmware/usb-modes.md#file-transfer-timing) for cards over 64 GiB. Three automatic dual mounts passed at High-Speed with that delay.
- [x] Verify 8 MiB SHA-256 checksums on both volumes after eject and reconnect at 480 Mb/s.

## v0.5.12 — Persistent settings

- [x] Save and restore [player preferences](../development/0512-ui.md) on internal storage. [Host tests](../development/0512-fat.md) cover validation and an offline backup overlay.
- [x] Verify [startup volume](../development/0512-settings.md) across linked Virtual Nano cold boots and normal shutdown.

## v0.5.11 — Persistent library and incremental verification

- [x] Restore a [card-specific SD catalog](../development/0511-library.md) and verify directory changes in the background. Host fixtures cover 813 tracks and edited, added, deleted, renamed and moved files.
- [x] Queue a manual [Rebuild Library](../development/0511-settings.md) from Settings. UI tests and host rebuild tests pass.
- [x] Verify [cached views on the Nano](../development/0511-library.md#nano-digital-measurements). Artists and Albums opened in 71–109 ms from Select across four restarts. Manual rebuild restored 813 tracks.

## v0.5.10 — Faster first Artists and Albums open

- [x] Reserve [128 KiB for the mount catalog](../development/0510-memory.md) and keep Files independent of [background indexing](../development/0510-core.md).
- [x] Verify [first-open latency](../development/0510-bench.md) on the linked Virtual Nano. Both views needed zero additional sector reads after indexing 256 tracks. Host tests cover card replacement and overflow.
- [x] Measure [USB-powered Nano browsing](../development/0510-bench.md#nano-hw-100-digital-check) on 813 tracks. After indexing, Artists opened in 61 ms and Albums in 62 ms. Artists took 6.54 s during a fresh scan.

## v0.5.9 — Auto Power Off, shutdown and battery management

- [x] [Linked display timeout](../development/059-timeout.md) blanks the OLED while playback continues. Wake preserves the playing track and library selection.
- [x] [Three-second shutdown](../development/059-power.md#replay) supports early cancellation and checks audio, storage and panel retirement in Virtual Nano.
- [x] [Auto Power Off](../development/059-settings.md) defaults to five minutes. Linked tests verify idle reset and delayed latch release. Host tests cover playback, pause and USB exclusions.
- [x] [Fixed battery badge](../development/059-badge.md) keeps the bolt across all USB states. [Timer lists](../development/059-settings.md) distinguish the cursor from the saved value in pixel tests.
- [x] [Low-battery replay](../development/059-power.md#low-battery) covers sustained low readings, recovery, stale samples and USB attachment. Packet tests check the host write and eject guard.
- [x] [Linked GPIO2.6 tests](../development/059-latch-sim.md) verify latch release on battery and deferral during USB power, button hold and explicit HID shutdown.
- [x] [HW 1.0.0 battery shutdown and restart](../development/059-power.md#battery-restart-on-hw-100) returned to Home with a three-second hold and fresh uptime.

## v0.5.8 — Battery and charging on the Echo Nano

[Factory gauge trace](../development/058-battery.md#factory-gauge) · [Design references](../development/058-battery.md#pixel-verification) · [Gauge tests](../development/058-gauge.md) · [Linked replay](../development/058-adc.md#linked-player-integration) · [OLED results](../development/058-ui.md) · [Hardware reader](../development/058-telemetry.md) · [Completed memory work](#v057--memory-management)

- [x] Verify all eight 128 × 32 reference frames against the designer’s sheet. All 524,288 source pixels in the display areas matched.
- [x] Test the [gauge model](../development/058-battery.md#factory-gauge) across thresholds, noisy readings, stale samples and USB transitions.
- [x] Share the ADC with the rocker and verify uninterrupted playback and responsive controls during sampling in linked replay.
- [x] Match [all eight designs](../development/058-battery.md#pixel-verification) in host UI tests with zero differing pixels per frame.
- [x] Show [estimated percentage and factory-style charging and full indicators](../development/058-gauge.md#factory-scale-and-percentage). Fall back to USB power or unknown when samples expire.

## v0.5.7 — Memory management

- [x] Compare [linked code, constants and feature estimates](../verification/metrics.md) to the previous release and flag the largest changes.
- [x] Recover [480 bytes locally](../development/057-memory.md#image-savings) through MP3 table removal and simpler window selection.
- [x] Verify playback, browsing and USB with the optimized linked player.
- [x] Map [buffer lifetimes](../development/057-lifetimes.md) and exercise successful and failed handoffs.
- [x] Test a [shorter Core B copy](../development/057-coreb.md) including startup, decode and faults. Keep the verified layout.
- [x] Check both [unallocated intervals](../development/057-memory.md#sysram0-ownership) through simulated mode changes and recovery.

## v0.5.6 — USB DAC error states

- [x] Match all [four error designs](../development/056-usb-dac-errors.md) with zero differing simulator pixels.
- [x] Gate the retry prompt and click on device capability. Hold exits all four states.
- [x] Verify timeout, retry and resumed stereo playback in the [linked simulator](../firmware/usb-modes.md#dac-error-recovery).

## v0.5.5 — USB DAC controls and browser playback reliability

- [x] Match all three [128 × 32 USB DAC screens](../../docs/development/055-ui.md) pixel for pixel. Share Now Playing wheel controls and Volume Limit, and show independent pre-gain meters with peak hold.
- [x] Check gain ramps, continuous digital output during redraws, stopped streams and return to USB Control in [linked USB replay](../../docs/development/055-audio.md).
- [x] Match current FLAC decoder loops and [compare fused execution with single steps](../../docs/development/055-thumb.md).
- [x] [Measure Chromium playback headroom and queue reserve](../../docs/development/055-browser.md). The release check paired runs with a zero-underrun and zero-gap threshold on both fixtures.

## v0.5.4 — Library grouping and controls

- [x] Group [artists and albums](../../docs/development/054-groups.md) across catalog windows, including standalone Albums.
- [x] Read [late Unicode ID3 tags](../../docs/development/054-id3.md) and [fill missing labels](../../docs/development/metadata-coverage.md#v054-catalog-fallbacks). Compare host parser output with 738 source tracks.
- [x] Reverse Now Playing volume, fill all ten hold bars and keep the [SD pulse moving](../../docs/development/054-controls.md).
- [x] Use [one player memory layout](../../docs/development/player-recipe.md#player-memory) and retire the experimental index and RAM probes.

## v0.5.3 — Player controls and library browsing

[Release notes](../../CHANGELOG.md#v053) · [Downloads](https://github.com/jgennari/OpenDAC/releases/tag/v0.5.3) · [Release checks](https://github.com/jgennari/OpenDAC/actions/runs/51237782009)

The local v0.5.2 work shipped in v0.5.3. Public player images remain emulator-only.

- [x] Keep [music volume and mute](../../docs/development/music.md#now-playing) across tracks, Stop, sleep and standby. Hold the wheel for [five seconds from any screen](../../docs/development/052-standby.md) for standby.
- [x] Browse actual folders in Files, show track numbers in tagged views and [cache three recent pages](../../docs/development/052-cache.md). Keep the current screen during [SD reads](../../docs/development/music.md#waiting-for-storage) and let Back cancel.
- [x] Refresh the [OLED layout](../../docs/development/052-review.md#visual-fixes), [scroll long labels](../../docs/development/052-cards.md), show [stereo peaks](../../docs/development/052-meters.md), accelerate [volume changes](../../docs/development/052-volume.md) and [return to Now Playing](../../docs/development/052-idle.md) after five idle seconds.
- [x] Read [late FLAC tags](../../docs/development/052-flac-tags.md), [group repeated artists](../../docs/development/metadata-coverage.md#local-follow-up-after-live-browsing) and decode [LPC through order 32](../../docs/development/052-lpc.md). Verify [Shrike and three OLED frames](../../docs/development/052-review.md#nano-digital-check) digitally on HW 1.0.0.

### Memory research and verification

- [x] Recover 3,084 bytes with the [Thumb recipe](../../docs/development/player-recipe.md) and [OLED tables](../../docs/development/053-display-size.md). Keep the 192 KiB image and enforce [linker bounds](../../docs/development/053-layout.md).
- [x] [Evaluate cache RAM](../../docs/development/mount-cache-memory.md), [model sparse checkpoints](../../docs/development/cache-20k.md) and [trace Loader access](../../docs/development/cache-20k-handoff.md). Test [five guarded pages](../../docs/development/053-qualification.md) through standby, card reinsertion and USB mode changes on HW 1.0.0.
- [x] Prototype the private asynchronous index and sparse Files checkpoints. Verify [96 kHz FLAC in Chromium](../../docs/development/053-index.md#browser-playback-follow-up) with standard and indexed builds.

## v0.5.1 — Keep your place while browsing

[Interface study](https://opendac-nano-study-jg-821.joeygennari.chatgpt.site/) · [Implementation plan](../../docs/development/interface-v051.md) · [Linked comparison](../../docs/verification/interface-v051.md)

- [x] Separate focus and playback in a [three-row sliding browser](../../docs/development/051-browser.md). Show the parent, active track and distinguishing title suffixes across page changes.
- [x] Show [queue metadata, clocks and volume limits](../../docs/development/051-listening.md) with a fixed playback icon.
- [x] Preview [wheel holds](../../docs/development/051-input.md), pause on wake and clarify [media recovery, signal controls and USB File exit](../../docs/development/051-recovery.md).

## v0.5.0 — Unified single-binary firmware

The release used the same 192 KiB player binary in the emulator and on HW 1.0.0. It retired the 152 KiB layout, legacy emulator imports and separate virtual firmware paths.

- [x] **Emulator readiness (`thumb/` and `sim/src/nano/`):** Implement Cortex-M3 `WFI` (`0xbf30`) sleep/wake in [thumb/src/cpu.rs](../../thumb/src/cpu.rs) and host-side spin-loop fast-forwarding in [sim/src/nano/bus.rs](../../sim/src/nano/bus.rs) for SysTick wait loops, Core B mailbox polls and Core A idle loops. Remove the `0x5001_0ff0` (`virtual_wait`) and `0x5001_0ff4` (`PANEL_SHIFT`) paravirtual registers and 152 KiB legacy import paths from `sim/src/nano/`. Verify the unmodified hardware ELF runs with real bit-banged GPIO0 OLED I²C and zero audio underruns in desktop tests (`sim/tests/dual_core.rs`, `sim/tests/nano_endurance.rs`) and Chromium WASM (`scripts/web-smoke.sh`).
- [x] **Remove all virtual-only firmware paths (`board/`):** Delete `virtual_nano_irq`, `OPENDAC_VIRTUAL_NANO_IRQ`, `virtual_wait`, `PANEL_SHIFT`, `board/src/bin/player/memory.rs`, `burst = 16` and every `cfg!(virtual_nano_irq)` divergence across `board/src/decode_core.rs`, `board/src/decode_core/boot.rs`, [board/src/panel_bus.rs](../../board/src/panel_bus.rs), [board/src/bin/player.rs](../../board/src/bin/player.rs), `board/src/bin/player/media.rs`, `board/src/bin/player/native.rs`, `board/src/bin/player/native/render.rs`, `board/src/bin/player/native_output/io.rs`, `board/src/bin/player/size.rs` and [board/build.rs](../../board/build.rs) (including `-Oz` special-casing on `pvmp3_framedecoder.cpp` and `LAYOUT_STOCK_WINDOW`).
- [x] **Unify layout, build, packaging, metrics and CI (`src/`, `xtask/`, `sim/`, `scripts/`, `.github/`):** Replace `Target::Virtual` vs. `Target::Hardware` and all 152 KiB constants in [src/nano_layout/mod.rs](../../src/nano_layout/mod.rs) and `src/nano_layout/compatibility.rs` with one player layout. Collapse [xtask/src/player.rs](../../xtask/src/player.rs) and [scripts/player.sh](../../scripts/player.sh) to a single `opt-level=3` player build (keeping opt-in `--bench-gain` for private scope runs). Update `package_player.rs`, `package_hardware.rs`, `manifest.rs`, `memory.rs`, `metrics.rs`, `sim/src/web_shell.rs`, `sim/web/app.js`, `scripts/build-dist.sh` and GitHub Actions workflows so public releases ship the raw `.bin` from that single ELF while flashable 11 MiB `.candidate` slots, `--bench-gain` builds, stock dumps and bench receipts stay private. Add regression guards in [scripts/check-cleanup.sh](../../scripts/check-cleanup.sh) blocking `OPENDAC_VIRTUAL_NANO_IRQ`, `Target::Virtual` and two-size firmware references.
- [x] **Active documentation sweep:** Remove all references to separate "virtual firmware" and the 152 KiB vs. 192 KiB firmware split across `README.md`, `AGENTS.md`, `docs/*.md`, `docs/{development,firmware,hardware,simulator,verification}/`, `sim/README.md` and `sim/web/README.md`, keeping `docs/history/` untouched as historical record. Document the single-binary public raw `.bin` vs. private flashable `.candidate` boundary. Verify with `node scripts/check-doc-links.mjs` and `./scripts/build-dist.sh --verify`.

## v0.4.0 — Pre-v1 firmware hardening

The [unloaded HW 1.0.0 playback check](../../docs/verification/v040-nano.md) passed.

- [x] Capture crash state in SRAM, attempt DMA halt and codec mute, and support [USB read and clear after warm restart](../../docs/verification/crash.md). Audit both linked ELFs for panic paths.
- [x] Use one [session owner](../../docs/verification/session.md) for Music, Tools, USB modes, remount and quiescence. Block further use after unverified teardown.
- [x] Retire legacy non-IRQ playback, split [device and media loops](../../docs/verification/hygiene.md), centralize MMIO and stack bounds, and deny unsafe code by default.
- [x] Quiesce audio, storage and OLED in order through [USB Control](../../docs/verification/power.md). Bound peripheral waits and document [watchdog policy](../../docs/firmware/power.md#rknanod-watchdog-policy).
- [x] Gate low-RX headroom and linked simulator MSP/PSP peaks for both player builds in CI and record them in the [distribution manifest](../../docs/verification/metrics.md). Keep the 152 KiB Virtual Nano window.

## v0.3.4 — Library clarity and SD playback

- [x] Adapt high-rate SD read-ahead and pace gain updates. [Three 96 kHz tracks finished on hardware](../../docs/verification/high-rate-sd.md#digital-hardware-results).
- [x] Bound live Tools volume polling and finish interrupted codec transfers. [Unloaded Nano sweep](../../docs/verification/live-tools.md#unloaded-hardware-retest) completed with five volume changes and no underflows.
- [x] Distinguish [duplicate track titles](../../docs/development/music.md#duplicate-titles) within each loaded catalog window. [Virtual Nano OLED and host checks](../../docs/development/music.md#duplicate-title-verification)
- [x] Draw ampersands in OLED music labels and skip unsupported characters when drawing, scrolling and truncating titles. [Build and test](../../README.md#build-and-test)
- [x] Restore readable files when extracting public player ZIPs with macOS `unzip`. [Host packaging checks](../../docs/verification/player-archive.md)

## v0.3.3 — OpenDAC.io emulator controls

- [x] Present Echo Nano firmware first on OpenDAC.io, with visible firmware and virtual SD controls and keyboard help in the [browser emulator toolbar](../../sim/web/README.md#use-the-emulator).

## v0.3.2 — Live Signal Tools

- [x] Move [Tools](../../docs/firmware/live-tools.md) to the player's IRQ output with live edits, pause, resume, Stop and shared volume limits. [Virtual Nano checks](../../docs/verification/live-tools.md)
- [x] Publish [versioned changelog entries](../../docs/releases.md#release-notes) with GitHub Releases.

## v0.3.1 — Codebase cleanup

The [migration and verification evidence](../cleanup.md) records the playback regressions checked, the recovery inputs used and which artifacts were public.

- [x] Record [baseline builds and regression results](../../docs/cleanup.md#comparison-with-a90bdd8).
- [x] Verify [release archives](../../docs/verification/player-archive.md) in Rust.
- [x] Rename [connected device controls](../../docs/simulator/connected-device.md) and organize [research](../../docs/development/driver-audit.md) and [documentation](../../docs/README.md).
- [x] Share the Thumb interpreter with [offline Loader verification](../../docs/cleanup-loader.md).
- [x] Unify [player builds](../../docs/development/player-recipe.md) in Rust.
- [x] Replace [private playback verification](../../docs/verification/hardware-replay.md) with Rust and remove the Python dependency.
- [x] Centralize [player memory limits](../../docs/firmware/player-layout.md) and preserve compatibility with saved images.
- [x] Rename [firmware interfaces](../../docs/firmware/player-build.md) and retire obsolete build profiles.
- [x] Migrate [OpenDAC build names](../../docs/development/build-identity.md) and add a [regression check](../../docs/development/cleanup-guard.md).
- [x] Verify [host, firmware, desktop and browser behavior](../../docs/cleanup.md#verified-distribution) on the integrated commit.

## Earlier verification evidence

| Area | Evidence and scope |
| --- | --- |
| Player layout | [224 KiB image and 220 KiB mirror](../firmware/memory-map.md) passed [unloaded digital playback and rollback](../development/rx224.md) on one Nano. |
| Memory v0.5.7 | [Local build](../development/057-memory.md) recovered 480 bytes before the startup page. [Linked handoffs](../development/057-lifetimes.md) passed. That release retained its original mirror. |
| Library heading | [Host tests](../development/music.md#waiting-for-storage) verify both preview paths restore the heading on click during a pending read. |
| Unified player v0.5.0 | [Desktop and staged web playback](../simulator/virtual-nano-dual-core.md#local-timing-checks) use the same 192 KiB IRQ player image as the Nano. The emulator models WFI sleep, loop/delay fusion, and bit-banged GPIO0 OLED I²C with zero audio underruns. |
| Library | [Read-only FAT32 paging and early play](../firmware/board-library.md#browser-and-playback-limits), [single-row navigation](../history/top-button-navigation.md), [bounded WAV tags](../../src/metadata/tests.rs) and [artist, album and track ordering](../../board/src/library/player/compact.rs) work within [catalog limits](../history/large-card.md). |
| Playback | [Core B decodes FLAC and MP3, Core A feeds WAV](../history/engine-verification.md). Linked tests cover [PCM and EOF](../../sim/tests/dual_core.rs), [album advance, Stop and card recovery](../../sim/tests/nano_endurance.rs). |
| USB DAC v0.5.6 | [Four error frames](../development/056-usb-dac-errors.md) and [timeout recovery](../firmware/usb-modes.md#dac-error-recovery) passed in simulation. [Simulator frames](../development/055-ui.md) and [linked USB replay](../development/055-audio.md) cover controls, meters and digital output. |
| Nano hardware | The [v0.5.6 unloaded retest](../verification/v056-nano.md) reached 96 kHz EOF on the affected Nano without underruns or cleanup errors. Earlier builds passed [sustained SD playback](../firmware/player-stop.md#sustained-sd-playback-result) and [repeated digital 88.2/96 kHz EOF and restart](../firmware/audio-engine.md#same-boot-hardware-results). [v0.2.7 fixed unmute](../firmware/hardware-player-build.md#v027-unmute-timing) and passed short 96 kHz starts and Stops. The [unloaded v0.4.0 playback check](../verification/v040-nano.md) passed on HW 1.0.0. |
| Signal tools | [Muted waveform, edit and pause tests](../firmware/stream.md) passed on hardware. The [unloaded two-channel gain sweep](../verification/measure-tone.md#unloaded-full-scale-pcm-results) used a private bench image. |
