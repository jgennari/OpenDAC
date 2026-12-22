# OpenDAC firmware roadmap

**Goal** — On Echo Nano HW 1.0.0, open Player from Home and play a track on battery without a Mac or a full-card scan. Keep signal tools and USB control available on the same device.

## Unreleased

## v0.4.0 — Pre-v1 firmware hardening

Land these safety, ownership and observability prerequisites before sustained HW 1.0.0 and battery qualification.

- [ ] Capture crash telemetry and attempt fault mute on exception or panic. Record `CFSR`, `HFSR`, `MMFAR`, `BFAR`, the stacked frame, `MSP`/`PSP` and active state into a surviving SRAM/PMUSRAM breadcrumb in [player startup](board/src/bin/player.rs), halt I²S/DMA and best-effort mute before parking, expose read-and-clear over USB Control, and audit linked ELFs for unintended panic paths.
- [ ] Replace convention-based resource sharing with one explicit `SessionMode` owner. Enforce verified teardown (CAL retired, DMA halted, codec muted, SD idle) across Music, Live Signal Tools, USB DAC, USB File, SD remount and power quiescence around the shared SYSRAM0 arena in [player.ld](board/player.ld).
- [ ] Retire legacy non-IRQ branches and tighten `bin/player/` hygiene. Remove unused `#[cfg(not(feature = "audio-engine-output-irq"))]` paths from `board/src/bin/player/`, enforce `#![deny(unsafe_code)]` on the player binary, consolidate scattered MMIO bases into [registers.rs](board/src/registers.rs) and stack bounds into [nano_layout](src/nano_layout/mod.rs), and split monolithic `media.rs` / `player.rs` loops before adding USB DAC and power states.
- [ ] Wire [Power](docs/firmware/power.md) quiescence into the player and bound peripheral waits. Integrate `SilenceAudio → FinishStorage → BlankDisplay` into `board/src/bin/player/` and cover it in [endurance tests](sim/tests/nano_endurance.rs); audit `sar`, SD, I²C, USB and OLED polling loops for bounded timeouts and define RKNanoD watchdog policy for bench versus standalone battery runs.
- [ ] Track low-RX headroom and stack high-water marks in CI and `manifest.json`. Report and gate free bytes before `.high_page` for both ELFs and peak observed `MSP`/`PSP` watermarks from linked simulator runs; decide whether [Virtual Nano](docs/firmware/firmware-size.md) should keep the 152 KiB stock M0 cap or decouple its size and optimization budget from hardware. [Engineering checks](docs/verification/quality.md)

## v0.5.0 — Digital player & signal-tool qualification on HW 1.0.0

### Next hardware check

- [ ] Remove the SD card during playback on the Nano, reinsert it and restart playback without rebooting. Verify mute, queue cleanup and recovery through USB. Keep headphones and speakers disconnected pending [electrical qualification](docs/verification/analog-evidence.md).

### Player qualification

- [ ] Measure decoder and SD latency, minimum audio reserve, both stacks and Stop latency. Verify Core B retirement, shared memory ownership, clock changes and fault recovery under load. [Memory budget](docs/history/player-budget.md)
- [ ] Verify probe points, ground and voltage domain before connecting probes. Independently capture LRCK, BCLK and stereo data during repeated 88.2/96 kHz plays. Require correct frame order, positive timing margin and zero underruns. [Acceptance criteria](docs/firmware/audio-engine.md#ownership-and-acceptance)
- [ ] Extend the [standard headphone route](docs/firmware/hardware-player-build.md#playback-and-qualification-modes) tests to USB reset, cold starts, full albums, mixed-rate changes and repeated restarts. Verify sustained MP3, WAV and FLAC through exact EOF under SD, browsing and USB load. Include corrupt media and additional cards.
- [ ] Verify lower-rate [MP3 conversion](docs/firmware/hardware-player-build.md#playback-and-qualification-modes) across the supported rates and channels. Prove the SoC and DAC clocks before extending native output.
- [ ] Qualify autonomous DMA before enabling continuous append. Prove visibility, publication deadlines, exact retirement and safe halt under delays and faults. Repeat linked memory, Loader and candidate identity checks after integration. [Finite chains and IRQ handoff](docs/firmware/audio-engine.md#remaining-qualification)

### Signal tools

- [ ] Qualify [Live Signal Tools](docs/firmware/live-tools.md) on HW 1.0.0. Verify sustained battery playback, physical input, remote edits, fades, pause and Stop under load. Check silence, automatic remute and restart across consecutive runs. [Earlier streaming tests](docs/firmware/stream.md)
- [ ] Compare both channels against the simulator for tones, noise, sweeps and the full [Bench Test](docs/development/bench.md). Verify early Stop and record timing, memory and power limits.

## v0.6.0 — USB modes & cross-platform emulator parity

- [ ] Verify [USB DAC](docs/firmware/usb-modes.md) startup, packet pacing, drift and queue bounds on real hosts before sharing the PCM sink. Test read-only USB File ejection and return to USB Control.
- [ ] Test sustained desktop playback on Windows and Linux and compare timing with measured Nano output.

## v0.7.0 — Large-card library & physical controls

### Library and controls

- [ ] Retest the rocker, wheel and WebHID during page loads and playback. Verify cursor restoration, track replacement and stable gain across wake and navigation. Check [Library and Now Playing](docs/development/music.md) timing and OLED health when a replacement display is available.
- [ ] Benchmark cold and repeat entry on large, deep and fragmented cards. Target a usable page within 1 second of mount and input feedback within 100 ms. Record first PCM, scan time and peak RAM. Confirm unrelated albums do not delay first play and find the same track by folder, artist and album. [Scan measurements](docs/history/phase5.md)
- [ ] Group artists and albums across [catalog windows](docs/history/large-card.md#browsing-on-nano), read tags beyond the first sector and extend duplicate detection across windows. Keep Folders usable when the index fills.
- [ ] Show partial indexing progress, discard stale results on remount and bound background reads against refill deadlines. Measure whether repeat boots warrant a cache. Add internal music storage when available.

## v0.9.0 — Electrical & power qualification (RC)

Complete the v0.4.0–v0.7.0 checks above before running final analog and battery qualification.

- [ ] Complete [electrical qualification](docs/verification/analog-evidence.md). Verify rails, channel mapping, isolation, gain, noise, distortion, clipping, DC, transients, idle current and temperature. Compare unloaded and dummy-load captures with stock and v0.2.5 on the same fixture.
- [ ] Validate [power management](docs/firmware/power.md), charging, display timeout, low-battery shutdown and USB attach/detach. Run battery and USB endurance tests on the same build through repeated power cycles.

## v1.0.0 — Standalone Echo Nano HW 1.0.0 release

Complete the v0.9.0 release-candidate gates above before promoting the hardware image.

- [ ] Demonstrate battery cold boot, software and button Loader entry, failed-start recovery and verified slot restoration. Publish supported USB identity, compatibility, installation and [rollback instructions](docs/recovery.md) before physical distribution.

## Virtual Nano releases

- [ ] For each [release](docs/releases.md), verify archive checksums, desktop and browser boot, import, rollback and OpenDAC.io player identity. Keep the 192 KiB hardware image and bench receipts private.

## Verified baseline

| Area | What works |
| --- | --- |
| Virtual Nano v0.3.0 | [Desktop and staged web playback](docs/simulator/virtual-nano-dual-core.md#local-timing-checks) run the dual-core IRQ player. Local verification passed audio capture and rollback to v0.2.5. |
| Library | [Read-only FAT32 paging and early play](docs/firmware/board-library.md#browser-and-playback-limits), [single-row navigation](docs/history/top-button-navigation.md), [bounded WAV tags](src/metadata/tests.rs) and [artist, album and track ordering](board/src/library/player/compact.rs) work within [catalog limits](docs/history/large-card.md). |
| Playback | [Core B decodes FLAC and MP3, Core A feeds WAV](docs/history/engine-verification.md). Linked tests cover [PCM and EOF](sim/tests/dual_core.rs), [album advance, Stop and card recovery](sim/tests/nano_endurance.rs). |
| Nano hardware | Earlier builds passed [sustained SD playback](docs/firmware/player-stop.md#sustained-sd-playback-result) and [repeated digital 88.2/96 kHz EOF and restart](docs/firmware/audio-engine.md#same-boot-hardware-results). [v0.2.7 fixed unmute](docs/firmware/hardware-player-build.md#v027-unmute-timing) and passed short 96 kHz starts and Stops. |
| Signal tools | [Muted waveform, edit and pause tests](docs/firmware/stream.md) passed on hardware. The [unloaded two-channel gain sweep](docs/verification/measure-tone.md#unloaded-full-scale-pcm-results) used a private bench image. |

## Completed releases

### v0.3.4 — Library clarity and SD playback

- [x] Adapt high-rate SD read-ahead and pace gain updates. [Three 96 kHz tracks finished on hardware](docs/verification/high-rate-sd.md#digital-hardware-results).
- [x] Bound live Tools volume polling and finish interrupted codec transfers. [Unloaded Nano sweep](docs/verification/live-tools.md#unloaded-hardware-retest) completed with five volume changes and no underflows.
- [x] Distinguish [duplicate track titles](docs/development/music.md#duplicate-titles) within each loaded catalog window. [Virtual Nano OLED and host checks](docs/development/music.md#duplicate-title-verification)
- [x] Draw ampersands in OLED music labels and skip unsupported characters when drawing, scrolling and truncating titles. [Build and test](README.md#build-and-test)
- [x] Restore readable files when extracting public player ZIPs with macOS `unzip`. [Host packaging checks](docs/verification/player-archive.md)

### v0.3.3 — OpenDAC.io emulator controls

- [x] Present Echo Nano firmware first on OpenDAC.io, with visible firmware and virtual SD controls and keyboard help in the [browser emulator toolbar](sim/web/README.md#use-the-emulator).

### v0.3.2 — Live Signal Tools

- [x] Move [Tools](docs/firmware/live-tools.md) to the player's IRQ output with live edits, pause, resume, Stop and shared volume limits. [Virtual Nano checks](docs/verification/live-tools.md)
- [x] Publish [versioned changelog entries](docs/releases.md#release-notes) with GitHub Releases.

### v0.3.1 — Codebase cleanup

Track the [migration and verification evidence](docs/cleanup.md). Preserve playback behavior, recovery inputs and the boundary between public and private artifacts.

- [x] Record [baseline builds and regression results](docs/cleanup.md#comparison-with-a90bdd8).
- [x] Verify [release archives](docs/verification/player-archive.md) in Rust.
- [x] Rename [connected device controls](docs/simulator/connected-device.md) and organize [research](docs/development/driver-audit.md) and [documentation](docs/README.md).
- [x] Share the Thumb interpreter with [offline Loader verification](docs/cleanup-loader.md).
- [x] Unify [player builds](docs/development/player-recipe.md) in Rust.
- [x] Replace [private playback verification](docs/verification/hardware-replay.md) with Rust and remove the Python dependency.
- [x] Centralize [player memory limits](docs/firmware/player-layout.md) and preserve compatibility with saved images.
- [x] Rename [firmware interfaces](docs/firmware/player-build.md) and retire obsolete build profiles.
- [x] Migrate [OpenDAC build names](docs/development/build-identity.md) and add a [regression check](docs/development/cleanup-guard.md).
- [x] Verify [host, firmware, desktop and browser behavior](docs/cleanup.md#verified-distribution) on the integrated commit.

## Regression policy

Keep production builds independent of [stock fixtures](docs/history/stock-options.md). Preserve headless [device and Loader access](docs/deploy.md), [codec regression tests](docs/verification/codec-comparison.md), [timed shutdown and fault lockouts](docs/history/shutdown-v02.md). Record offline, Nano digital and measured analog results separately in the linked docs. Update the next task as each check passes.
