# OpenDAC firmware roadmap

**Goal** — On Echo Nano HW 1.0.0, open Player from Home and play a track on battery without a Mac or a full-card scan. Keep signal tools and USB control available on the same device.

## Unreleased

### Nano library qualification

#### Cache performance and RAM ownership

- [ ] Measure cache misses and SD reads on HW 1.0.0 for Files, Artists and Albums. Include Back after paging through a child folder.
- [ ] Compare first and repeat visits while idle and during FLAC playback. Record time to the first usable row, missed inputs, stale results and audio underruns.
- [ ] Verify a true battery cold start and fault recovery on hardware. [Standby, Loader resets and simulated crashes](docs/development/053-qualification.md) cover different conditions.
- [ ] Check card swaps, cold boot and USB File and DAC handoffs with cached listings. Confirm no stale entries survive a remount and the reserved RAM stays untouched.

#### Nano interface checks carried over from v0.5.2

- [ ] Check Home and Library for tearing and confirm [single-step row changes](docs/panel-bus.md) on the physical OLED.
- [ ] Check Too Sweet tags, Gracie Abrams grouping and scan latency on a large card. Exercise open, cancel, Back, pause, standby and wake.
- [ ] Check fast wheel turns during codec startup. The simulator covered a single detent after a track switch.
- [ ] Assess volume feel, list refresh and meter visibility. Measure playback continuity and power draw with meters active.

## v0.5.6 — USB DAC error states

- [ ] Match the [four USB DAC error designs](docs/development/056-usb-dac-errors.md) pixel for pixel on the 128 × 32 one-bit display. Cover known cause with code, cause only, code only and generic failure.
- [ ] Show and enable CLICK RETRY only when the device can retry. Keep HOLD TO EXIT available in all four states. Treat E03 and E12 as examples.
- [ ] Require zero differing pixels against all four reference frames. Test retry, exit and recovery to playback in the simulator and check the physical OLED separately.

## v0.5.7 — Memory management

Recover room for new features in the 192 KiB player and identify which RAM regions we can safely reuse. The [v0.5.5 memory map](docs/firmware/memory-map.md) recorded 5,772 bytes free before the startup page.

- [ ] Extend the [build metrics](docs/verification/metrics.md) with code, constants and approximate per-feature sizes. Compare each build with the previous release and flag the largest changes.
- [ ] Reduce the largest code and table costs. Report bytes saved against the sprint baseline and verify playback, browsing and USB in the linked simulator.
- [ ] Map scratch, cache, decoder and USB buffer lifetimes across boot, playback, mode changes and recovery. Test that each owner releases shared space before the next uses it.
- [ ] Assess whether Core B can copy less than 188 KiB. Measure RAM savings separately from image savings and check worker startup, decoding and fault handling.
- [ ] Investigate the 185 KiB SYSRAM0 gap and the [reserved 20 KiB](docs/development/cache-20k-handoff.md) separately. Keep both out of the usable budget until HW 1.0.0 checks establish ownership across cold boot, Loader return and recovery.

## v0.6.0 — Digital player & signal-tool qualification on HW 1.0.0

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

## v0.7.0 — USB modes & cross-platform emulator parity

- [ ] Verify [USB DAC](docs/firmware/usb-modes.md) startup, packet pacing, drift and queue bounds on real hosts before sharing the PCM sink. Test read-only USB File ejection and return to USB Control.
- [ ] Test sustained desktop playback on Windows and Linux and compare timing with measured Nano output.

## v0.8.0 — Large-card library & physical controls

### Library and controls

- [ ] Compare v0.5.0 and v0.5.1 with a first-time listener. Record wrong turns, time to first audio, recognition of the active song and version suffix, and asleep pause behavior. [Simulator comparison](docs/verification/interface-v051.md)

- [ ] Retest the rocker, wheel and WebHID during page loads and playback. Verify cursor restoration, track replacement and stable gain across wake and navigation. Check [Library and Now Playing](docs/development/music.md) timing and OLED health when a replacement display is available.
- [ ] Benchmark cold and repeat entry on large, deep and fragmented cards. Target a usable page within 1 second of mount and input feedback within 100 ms. Record first PCM, scan time and peak RAM. Confirm unrelated albums do not delay first play and find the same track by folder, artist and album. [Scan measurements](docs/history/phase5.md)
- [ ] Extend duplicate track hints across [catalog windows](docs/history/large-card.md#browsing-on-nano).
- [ ] Show partial indexing progress, discard stale results on remount and bound background reads against refill deadlines. Measure whether repeat boots warrant a cache. Add internal music storage when available.

## v0.9.0 — Electrical & power qualification (RC)

Complete the v0.4.0–v0.8.0 checks above before running final analog and battery qualification.

- [ ] Verify the [battery hold circuit](docs/firmware/power.md#battery-usb-and-power-hold), USB behavior and restart electrically before implementing true power-off.
- [ ] Complete [electrical qualification](docs/verification/analog-evidence.md). Verify rails, channel mapping, isolation, gain, noise, distortion, clipping, DC, transients, idle current and temperature. Compare unloaded and dummy-load captures with stock and v0.2.5 on the same fixture.
- [ ] Validate [power management](docs/firmware/power.md), charging, display timeout, low-battery shutdown and USB attach/detach. Run battery and USB endurance tests on the same build through repeated power cycles.

## v1.0.0 — Standalone Echo Nano HW 1.0.0 release

Complete the v0.9.0 release-candidate gates above before promoting the hardware image.

- [ ] Demonstrate battery cold boot, software and button Loader entry, failed-start recovery and verified slot restoration. Publish supported USB identity, compatibility, installation and [rollback instructions](docs/recovery.md) before physical distribution.

## Release verification

- [ ] For each [release](docs/releases.md), verify archive checksums, desktop and browser boot, import and OpenDAC.io player identity. Keep flashable `.candidate` slots, `--bench-gain` builds and bench receipts private until v1.0.0.

## Verified baseline

| Area | What works |
| --- | --- |
| Unified player v0.5.0 | [Desktop and staged web playback](docs/simulator/virtual-nano-dual-core.md#local-timing-checks) run the unified single-binary 192 KiB IRQ player identically to Echo Nano HW 1.0.0. The emulator models WFI sleep, loop/delay fusion, and bit-banged GPIO0 OLED I²C with zero audio underruns. |
| Library | [Read-only FAT32 paging and early play](docs/firmware/board-library.md#browser-and-playback-limits), [single-row navigation](docs/history/top-button-navigation.md), [bounded WAV tags](src/metadata/tests.rs) and [artist, album and track ordering](board/src/library/player/compact.rs) work within [catalog limits](docs/history/large-card.md). |
| Playback | [Core B decodes FLAC and MP3, Core A feeds WAV](docs/history/engine-verification.md). Linked tests cover [PCM and EOF](sim/tests/dual_core.rs), [album advance, Stop and card recovery](sim/tests/nano_endurance.rs). |
| Nano hardware | Earlier builds passed [sustained SD playback](docs/firmware/player-stop.md#sustained-sd-playback-result) and [repeated digital 88.2/96 kHz EOF and restart](docs/firmware/audio-engine.md#same-boot-hardware-results). [v0.2.7 fixed unmute](docs/firmware/hardware-player-build.md#v027-unmute-timing) and passed short 96 kHz starts and Stops. The [unloaded v0.4.0 playback check](docs/verification/v040-nano.md) passed on HW 1.0.0. |
| Signal tools | [Muted waveform, edit and pause tests](docs/firmware/stream.md) passed on hardware. The [unloaded two-channel gain sweep](docs/verification/measure-tone.md#unloaded-full-scale-pcm-results) used a private bench image. |

## Completed releases

### v0.5.5 — USB DAC controls and browser playback reliability

- [x] Match all three [128 × 32 USB DAC screens](docs/development/055-ui.md) pixel for pixel. Share Now Playing wheel controls and Volume Limit, and show independent pre-gain meters with peak hold.
- [x] Check gain ramps, continuous digital output during redraws, stopped streams and return to USB Control in [linked USB replay](docs/development/055-audio.md). Physical host and analog checks remain open.
- [x] Match current FLAC decoder loops and [compare fused execution with single steps](docs/development/055-thumb.md).
- [x] [Measure Chromium playback headroom and queue reserve](docs/development/055-browser.md). Require consecutive pre-tag passes with zero underruns and queue gaps on both fixtures.

### v0.5.4 — Library grouping and controls

- [x] Group [artists and albums](docs/development/054-groups.md) across catalog windows, including standalone Albums.
- [x] Read [late Unicode ID3 tags](docs/development/054-id3.md) and [fill missing labels](docs/development/metadata-coverage.md#v054-catalog-fallbacks). Compare host parser output with 738 source tracks.
- [x] Reverse Now Playing volume, fill all ten hold bars and keep the [SD pulse moving](docs/development/054-controls.md).
- [x] Use [one player memory layout](docs/development/player-recipe.md#player-memory) and retire the experimental index and RAM probes. Keep 20 KiB reserved pending hardware qualification.

### v0.5.3 — Player controls and library browsing

[Release notes](CHANGELOG.md#v053) · [Downloads](https://github.com/jgennari/OpenDAC/releases/tag/v0.5.3) · [Release checks](https://github.com/jgennari/OpenDAC/actions/runs/51237782009)

The local v0.5.2 work shipped in v0.5.3. Public player images remain emulator-only.

- [x] Keep [music volume and mute](docs/development/music.md#now-playing) across tracks, Stop, sleep and standby. Hold the wheel for [five seconds from any screen](docs/development/052-standby.md) for standby.
- [x] Browse actual folders in Files, show track numbers in tagged views and [cache three recent pages](docs/development/052-cache.md). Keep the current screen during [SD reads](docs/development/music.md#waiting-for-storage) and let Back cancel.
- [x] Refresh the [OLED layout](docs/development/052-review.md#visual-fixes), [scroll long labels](docs/development/052-cards.md), show [stereo peaks](docs/development/052-meters.md), accelerate [volume changes](docs/development/052-volume.md) and [return to Now Playing](docs/development/052-idle.md) after five idle seconds.
- [x] Read [late FLAC tags](docs/development/052-flac-tags.md), [group repeated artists](docs/development/metadata-coverage.md#local-follow-up-after-live-browsing) and decode [LPC through order 32](docs/development/052-lpc.md). Verify [Shrike and three OLED frames](docs/development/052-review.md#nano-digital-check) digitally on HW 1.0.0.

#### Memory research and verification

- [x] Recover 3,084 bytes with the [Thumb recipe](docs/development/player-recipe.md) and [OLED tables](docs/development/053-display-size.md). Keep the 192 KiB image and enforce [linker bounds](docs/development/053-layout.md).
- [x] [Evaluate cache RAM](docs/development/mount-cache-memory.md), [model sparse checkpoints](docs/development/cache-20k.md) and [trace Loader access](docs/development/cache-20k-handoff.md). Test [five guarded pages](docs/development/053-qualification.md) through standby, card reinsertion and USB mode changes on HW 1.0.0.
- [x] Prototype the private asynchronous index and sparse Files checkpoints. Verify [96 kHz FLAC in Chromium](docs/development/053-index.md#browser-playback-follow-up) with standard and indexed builds.

### v0.5.1 — Keep your place while browsing

[Interface study](https://opendac-nano-study-jg-821.joeygennari.chatgpt.site/) · [Implementation plan](docs/development/interface-v051.md) · [Linked comparison](docs/verification/interface-v051.md)

- [x] Separate focus and playback in a [three-row sliding browser](docs/development/051-browser.md). Show the parent, active track and distinguishing title suffixes across page changes.
- [x] Show [queue metadata, clocks and volume limits](docs/development/051-listening.md) with a fixed playback icon. Defer meters pending profiling.
- [x] Preview [wheel holds](docs/development/051-input.md), pause on wake and clarify [media recovery, signal controls and USB File exit](docs/development/051-recovery.md).

### v0.5.0 — Unified single-binary firmware

Run the exact same 192 KiB player binary in the emulator and on HW 1.0.0. Drop the 152 KiB vs. 192 KiB split, legacy emulator import compatibility and separate "virtual firmware" code paths; preserve `docs/history/` as an archive of earlier trials.

- [x] **Emulator readiness (`thumb/` and `sim/src/nano/`):** Implement Cortex-M3 `WFI` (`0xbf30`) sleep/wake in [thumb/src/cpu.rs](thumb/src/cpu.rs) and host-side spin-loop fast-forwarding in [sim/src/nano/bus.rs](sim/src/nano/bus.rs) for SysTick wait loops, Core B mailbox polls and Core A idle loops. Remove the `0x5001_0ff0` (`virtual_wait`) and `0x5001_0ff4` (`PANEL_SHIFT`) paravirtual registers and 152 KiB legacy import paths from `sim/src/nano/`. Verify the unmodified hardware ELF runs with real bit-banged GPIO0 OLED I²C and zero audio underruns in desktop tests (`sim/tests/dual_core.rs`, `sim/tests/nano_endurance.rs`) and Chromium WASM (`scripts/web-smoke.sh`).
- [x] **Remove all virtual-only firmware paths (`board/`):** Delete `virtual_nano_irq`, `OPENDAC_VIRTUAL_NANO_IRQ`, `virtual_wait`, `PANEL_SHIFT`, `board/src/bin/player/memory.rs`, `burst = 16` and every `cfg!(virtual_nano_irq)` divergence across `board/src/decode_core.rs`, `board/src/decode_core/boot.rs`, [board/src/panel_bus.rs](board/src/panel_bus.rs), [board/src/bin/player.rs](board/src/bin/player.rs), `board/src/bin/player/media.rs`, `board/src/bin/player/native.rs`, `board/src/bin/player/native/render.rs`, `board/src/bin/player/native_output/io.rs`, `board/src/bin/player/size.rs` and [board/build.rs](board/build.rs) (including `-Oz` special-casing on `pvmp3_framedecoder.cpp` and `LAYOUT_STOCK_WINDOW`).
- [x] **Unify layout, build, packaging, metrics and CI (`src/`, `xtask/`, `sim/`, `scripts/`, `.github/`):** Replace `Target::Virtual` vs. `Target::Hardware` and all 152 KiB constants in [src/nano_layout/mod.rs](src/nano_layout/mod.rs) and `src/nano_layout/compatibility.rs` with one player layout. Collapse [xtask/src/player.rs](xtask/src/player.rs) and [scripts/player.sh](scripts/player.sh) to a single `opt-level=3` player build (keeping opt-in `--bench-gain` for private scope runs). Update `package_player.rs`, `package_hardware.rs`, `manifest.rs`, `memory.rs`, `metrics.rs`, `sim/src/web_shell.rs`, `sim/web/app.js`, `scripts/build-dist.sh` and GitHub Actions workflows so public releases ship the raw `.bin` from that single ELF while flashable 11 MiB `.candidate` slots, `--bench-gain` builds, stock dumps and bench receipts stay private. Add regression guards in [scripts/check-cleanup.sh](scripts/check-cleanup.sh) blocking `OPENDAC_VIRTUAL_NANO_IRQ`, `Target::Virtual` and two-size firmware references.
- [x] **Active documentation sweep:** Remove all references to separate "virtual firmware" and the 152 KiB vs. 192 KiB firmware split across `README.md`, `AGENTS.md`, `docs/*.md`, `docs/{development,firmware,hardware,simulator,verification}/`, `sim/README.md` and `sim/web/README.md`, keeping `docs/history/` untouched as historical record. Document the single-binary public raw `.bin` vs. private flashable `.candidate` boundary. Verify with `node scripts/check-doc-links.mjs` and `./scripts/build-dist.sh --verify`.

### v0.4.0 — Pre-v1 firmware hardening

The [unloaded HW 1.0.0 playback check](docs/verification/v040-nano.md) passed. Broader hardware and analog qualification remain open.

- [x] Capture crash state in SRAM, attempt DMA halt and codec mute, and support [USB read and clear after warm restart](docs/verification/crash.md). Audit both linked ELFs for panic paths.
- [x] Use one [session owner](docs/verification/session.md) for Music, Tools, USB modes, remount and quiescence. Block further use after unverified teardown.
- [x] Retire legacy non-IRQ playback, split [device and media loops](docs/verification/hygiene.md), centralize MMIO and stack bounds, and deny unsafe code by default.
- [x] Quiesce audio, storage and OLED in order through [USB Control](docs/verification/power.md). Bound peripheral waits and document [watchdog policy](docs/firmware/power.md#rknanod-watchdog-policy).
- [x] Gate low-RX headroom and linked simulator MSP/PSP peaks for both player builds in CI and record them in the [distribution manifest](docs/verification/metrics.md). Keep the 152 KiB Virtual Nano window.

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
