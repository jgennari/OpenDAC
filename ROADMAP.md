# OpenDAC firmware roadmap

**Goal.** Make the Echo Nano HW 1.0.0 a standalone music player first. Power on into Home, open Player, find a track and play it without a Mac or a full-card scan. Keep signal and measurement tools in the same menu. Both use the same native Rust audio engine and support OpenDAC Live.

**Current priority — reliable SD playback for v0.2.** The [installed player](docs/player-stop.md#sustained-sd-playback-result) sustained the same physical FLAC for 3:51.38 before a planned Back, with at least 93 ms of queued audio. The earlier builds ran dry after 8.73 and 9.29 seconds. A clean [timed shutdown](docs/shutdown-v02.md#v02-decision) is accepted for v0.2. Keep the jack empty for bench work. See [Phase 5 evidence](docs/phase5.md) for earlier trials. The owner confirmed the OLED is broken. Defer physical OLED checks until replacement hardware is available. Use an unloaded scope for output qualification.

Earlier checks include [wheel controls and output](docs/bench.md#owner-confirmation-before-the-64-kib-trial), six muted [headless buffered sine runs](docs/stream.md#nano-digital-measurements), 12 [waveform matrix runs](docs/stream.md#muted-bench-waveform-matrix) and six [edit and pause runs](docs/stream.md#muted-live-edits-and-pause). Play starts the selected signal tool directly. Three [USB Loader handoff captures](docs/dma-audit.md#usb-loader-handoff) showed no active DMA channels. Verify scratch visibility and safe channel release before any backend change.

## Virtual Nano

- [x] Configure [version-tag releases](docs/releases.md) to package the verified integrated player with the desktop builds and deploy the same player to OpenDAC.io.
- [x] Verified [v0.1.1](https://github.com/jgennari/OpenDAC/releases/tag/v0.1.1) end to end. The [tag workflow](https://github.com/jgennari/OpenDAC/actions/runs/50509579221) published all four archives and deployed OpenDAC.io. All download checksums passed. The website served the identical 155,648-byte release player, and the browser passed boot, navigation, restart and local import recovery checks.

- [x] Run local firmware in the [desktop and browser emulator](docs/virtual-nano.md). Boot the linked 64, 96 and 152 KiB menus from their reset vectors, drive GPIO inputs and render OLED writes. Preserve distinct verified RX builds in `target/firmware/`.
- [x] Load local media as read-only FAT32 storage and capture firmware-generated stereo samples. Exercise WAV, FLAC and MP3 in native and WebAssembly runs.
- [x] [Sustain a full FLAC in Virtual Nano](docs/player-stop.md#sustained-playback-in-virtual-nano). The original RX image played 3:52.28 of generated stereo audio twice. All 11,149,440 output frames matched on both passes, and the second pass verified continuous delivery.
- [ ] Compare sustained audio timing against hardware and test desktop playback on Windows and Linux. Model additional peripherals and asynchronous interrupts as required by future builds.

## Integrated player verification

The [installed player](docs/player-stop.md#artists-lockout-on-the-diagnostic-build) uses 150,724 bytes before its 4 KiB proof page, leaving 828 bytes free. Both pinned Loader replays reached Reset with the full 155,648-byte segment. The [player build](docs/firmware-size.md#integrated-player) now checks the [memory layout](docs/player-budget.md#linked-live-player-memory-qualification) on every verification run.

- [x] Exercise two consecutive passes through a short FLAC → WAV → MP3 album on Virtual Nano. Test manual Stop and restart, card removal and reinsertion separately.
- [x] Recheck mute before strict ASP shutdown and exercise timed shutdown, confirmed shutdown, restart and fault lockout in [offline replay](docs/shutdown-v02.md).

The 128 and 192 kbps MP3 tests each delivered 144,000 stereo frames over three seconds with zero modeled FIFO misses at 1.1 ms SD delay. Maximum sample error against FFmpeg was three PCM16 steps. USB replay verified host PCM reaching I²S, remute, sector reads, write rejection and return to Live Control. These short tests leave long-track throughput and physical USB behavior open.

- [x] Group [Home](docs/screens/home.png) into Player, Tools, USB and Settings in the integrated firmware and simulator. Use short marks for available pages and a taller mark for the current choice, including [Noise](docs/screens/noise.png). The smaller firmware profiles retain their flat menus.
- [x] Group Screen Timeout, Auto Advance and Volume Limit in [Settings](docs/screens/settings.png). Click to save for this session or go Back to cancel. Auto Advance starts on and player gain starts at 15% with a 100% cap.
- [x] Show elapsed time, duration, progress, animated playback bars and a distinct pause state on the shared [Now Playing screen](docs/music.md).
- [x] Browse and decode [MP3](docs/board-mp3.md) alongside WAV and FLAC. Use ID3 fields when available and estimate duration when no frame count is present.
- [x] Add [USB modes](docs/usb-modes.md) to Home. Boot into Live Control. Release the local player before switching to a stereo 48 kHz PCM16 USB DAC or a read-only SD volume.
- [x] Reduce FLAC decode and output work. The 152 KiB image matched 62,416 stereo frames with no modeled FIFO misses at 1.1, 2.1 and 2.7 ms SD delay per active read. At 2.1 ms the previous image emptied the ring at 49,040 frames.
- [x] Install the 152 KiB player, verify both flash slots and confirm Player Home, DAC identity, high-page execution and scratch on HW 1.0.0 over Live. Confirm return to Loader from the first integrated build.
- [x] Reproduce a Files-view TX deadline miss in the linked firmware. Move catalog restoration after audio teardown and [check populated catalogs](docs/player-stop.md).
- [x] Verify the digital Stop fix on the Nano with the same SD FLAC and a full Files index. Media, codec and PCM errors stayed zero.
- [x] Sustain the physical SD FLAC through a planned Stop within one second of EOF. Minimum reserve was 4,494 frames.
- [x] Accept clean timed shutdown for normal playback while preserving strict diagnostics, telemetry and fault lockout.
- [x] [Virtual Nano](docs/shutdown-v02.md#player-endurance) passed 100 timed Play/Stop cycles, pause/resume, mixed-track transitions and card removal/reinsertion.
- [x] [Reproduce the Artists lockout](docs/player-stop.md#artists-lockout-on-the-diagnostic-build) on hardware. PCM 35 occurred with 7,387 software frames queued.
- [x] [Service TX during metadata view changes](docs/player-stop.md#servicing-audio-during-catalog-navigation). The linked emulator reproduced the failure and passed the patched build with 32 distinct artists.
- [x] [Page through large FAT32 libraries](docs/large-card.md) with wheel navigation, playback queue retention and tests through 2,049 tracks.
- [ ] Group artists and albums across windows and read tags beyond the first sector.
- [x] Decode 88.2 and 96 kHz stereo FLAC offline and stop before high-rate software starvation. [Compatibility and tests](docs/large-card.md#playback-limits)
- [x] Exercise [Core B clocks](docs/playback-clocks.md), [native DAC divisors](docs/rate-pair.md), [decode worker](docs/decode-core.md) and [I²S DMA](docs/audio-dma.md) offline with the [native session](docs/native-session.md).
- [x] Match both full 24-bit originals through the [modeled DMA boundary](docs/native-pipeline.md) and profile selected blocks in the [linked Cortex-M3 worker](docs/worker-bench.md).
- [x] Record the [USB Loader Core B register state](docs/cal-handoff.md#usb-loader-result-on-hw-100) on HW 1.0.0. Reset was asserted and the high memory domain powered.
- [x] Complete the [bounded CAL handshake and disconnected-pad DMA trials](docs/native-trials.md) on the Nano after USB Loader boot. The monitor reported restored state after the handshake and after finite silent TX at both programmed rates.
- [ ] Qualify runtime Core B retirement and SRAM ownership, DMA sample visibility, and boosted clock transitions under SD and UI load.
- [x] Complete the full 96 kHz stereo 24-bit FLAC recording with CAL code in HIGHRAM1. D8, f9 and f11 each reached EOF at 16,416,000 frames with zero underflows, zero cleanup error and timed shutdown. [Native trials](docs/native-trials.md#integrated-player)
- [x] Route supported 24-bit stereo 44.1 and 48 kHz FLAC through Core B in the experimental native player. The failing 44.1 kHz file completed all 7,525,720 frames. A 48 kHz file passed a short playback and Stop test. [Hardware regression](docs/native-trials.md#base-rate-pcm24-regression)
- [x] Verify 88.2 kHz startup, cadence and EOF on the USB-powered Nano. F11 passed 88.2 → 96 → 88.2 kHz with Back between plays and then completed 14,985,173 frames at 88.2 kHz with zero underflows. [Native trials](docs/native-trials.md#integrated-player)
- [x] [Retest Files → Artists → Albums → Files](docs/large-card.md#hardware-retest) during playback with the original card and a full first window.
- [ ] Repeat the digital lifecycle on HW 1.0.0. Measure both output channels for transients and residual DC, and measure idle power.
- [ ] Verify natural EOF, full album playback, additional cards, stack margin and battery cold boot.
- [ ] On the Nano, verify sustained MP3 playback, USB audio startup and clock drift, SD ejection, and switching back to Live Control on real hosts.

## Decisions to preserve

- **Stock belongs in the test suite.** Keep the verified 1.6.0 dump local. Extract behavior, compare traces and explain differences. The shipping firmware must build without that dump, generated stock assembly or vendor routines. The [linked recorder and hybrid](docs/stock-options.md) are research fixtures. Stop optimizing their size or adding product features to them.
- **Live is a core feature.** Keep headless control, diagnostics and software Loader return working throughout development. Automate repeat runs. Request a physical action only when it resolves a named uncertainty or restores a device unreachable over USB.
- **Track evidence separately.** Label results as offline, Nano digital or measured analog. A pass in one category cannot close another. Record the build, test conditions, result and remaining uncertainty in the linked evidence before marking a milestone complete.

## Major objectives

### 1. Preserve automated development and recovery — working on the bench

[Live deployment](docs/deploy.md) has updated the primary slot, verified the secondary against stock and returned to USB control. The Nano completed three 144,000-frame muted runs and two early stops with the framebuffer readable.

**Keep passing** the Live health check, remote input and framebuffer mirror with the OLED absent, Loader acknowledgement and enumeration, primary readback, unchanged backup and return to Live. Keep [early boot recovery](docs/recovery.md) as a separate release requirement. A working software reset assumes the application can respond.

### 2. Finish the independent audio driver — complete for offline and muted digital operation

- [x] Export [normalized stock startup and active M33 shutdown](docs/codec-comparison.md#reproduce-offline) with read results, mask bytes, failures, GPIO, delay arguments and cleanup.
- [x] Run the [Rust recording backend](board/examples/codec_trace.rs) through rail startup, receiver setup, gain, isolated amplifier startup and both shutdown implementations. [Offline results](docs/codec-comparison.md#offline-results)
- [x] Compare [36 settings and 144 injected failures](docs/codec-comparison.md#offline-results) with a deliberate first-mismatch test. Verify [repeated stream teardown and recovery](docs/codec-comparison.md#independent-live-emulation).
- [x] Build Live independently, verify memory, USB service, mute, cleanup and Loader return in emulation, then repeat the [muted tests on HW 1.0.0](docs/codec-comparison.md#nano-digital-evidence).

All observed differences in the tested cases are accounted for. The hardware image keeps headphone power down. Amplifier sequencing, rail measurements and isolation remain simulated.

### 3. Prove controlled analog output — complete for Live bench use

The owner confirmed the earlier native editor works as expected on the Nano. [Bench evidence](docs/bench.md#nano-live-bench-acceptance) covers the installed image, startup checks and one scope input. Electrical qualification and standalone controls carry forward to objective 4.

- [x] Verify [wake behavior and muted Class H and low-gain staging](docs/wake-observations.md) across repeated early and timed stops. Review [stock power-off](docs/analog-controls.md) and prepare [stereo scope analysis](docs/measure-tone.md).
- [x] Complete one [unloaded GPIO1.4 cycle](docs/rail-bench.md) with headphone power down and verify digital cleanup. Physical rail measurements remain open.
- [x] Send one bounded, low-level stereo stimulus with automatic remute. The [first scope trial](docs/rail-bench.md#first-independent-scope-burst) produced a visible burst. The [two-second repeat](docs/rail-bench.md#two-second-scope-trial) showed steady output and return to baseline.
- [x] Verify frequency and amplitude on one scope input. [Capture A](docs/rail-bench.md#capture-a-scope-readings) showed 1.001 kHz and 31.5 mV RMS.
- [x] Observe the complete burst on one scope input. [Capture B](docs/rail-bench.md#capture-b-full-burst) showed a steady envelope and return to the visible baseline.
- [x] Run the [shared renderer and bench suite](docs/bench.md#offline-verification-and-remaining-work) in the simulator and emulated Cortex-M3 firmware. Verify full reference PCM, Stop, muted continuation, timed shutdown and fault lockout.
- [x] Install the [100 ms bench build](docs/bench.md#experimental-timed-shutdown), verify idle startup and observe the [Live channel preset on one scope input](docs/bench.md#nano-live-bench-acceptance).

### 4. Deliver the pocket audio lab — local bench working, streaming and electrical qualification open

Connect the [shared signal engine](docs/audio.md) to continuous [board playback](docs/stream.md). Support sine, other waveforms, noise, sweeps, pitch and stereo checks. Make local controls and Live agree on play state, level, frequency and channel routing.

#### Native audio integration plan

Keep the original 3A–3F labels for traceability. The remaining work below builds on the completed Live bench phase. Preserve diagnostic images, stock backups, Loader return and original captures.

- [x] **3D — Offline local and Live controls.** [Emulated wheel, mirror and PCM](docs/bench.md#phase-4-offline-evidence) cover the shared editor, 1 kHz reference, level, routing, waveform, pitch, arm expiry and Stop.
- [x] **3B — Offline buffering.** [Forty plans](board/tests/diagnostic_stream.rs) exercise two 128-frame buffers with UI and Live traffic. The target still uses polled TX.
- [x] **Direct Play.** Seven tool categories use the shared generator. The [14-stage Bench Test](src/signal/sequence.rs) renders 30 seconds of stereo PCM in host tests. Thumb replay verifies first audio and early Stop.
- [x] **Firmware size spike.** [Loader replays and player and USB queue measurements](docs/firmware-size.md) informed the 64 KiB profile. The original diagnostic limits are preserved.
- [x] **3D — Nano Live.** [Primary and backup readback, startup and Live input](docs/bench.md#phase-4-nano-digital-evidence) passed. The mirrored editor returned to 1 kHz without arming.
- [x] **3D — Bounded controls and output.** [Owner confirmed functional operation](docs/bench.md#owner-confirmation-before-the-64-kib-trial) on the original local bench.
- [x] **Memory trial.** [64 KiB execution and 16 KiB writable scratch](docs/firmware-size.md#64-kib-hardware-trial) passed on the Nano after USB reset. Software Loader returned from the muted trial and the 64 KiB bench passed Live wheel and readback checks.
- [ ] **3D — Remaining controls.** Verify the OLED health flag, Stop latency on hardware. Qualify active edits and audio pause/resume before enabling them.
- [ ] **3A and 3C — Output and lifecycle.** Compare two successive tool runs. Verify silence between them. Record timed shutdown and the next startup separately. Repeat early Stop, normal completion and recovery with Live available. Resolve the [board controls](docs/stock-rails.md), rail timing and isolation against the [electrical criteria](docs/analog-evidence.md). Verify current and temperature before extending powered idle.
- [x] **3B — Headless buffered TX.** [Two 128-frame stereo blocks, 48 kHz, 32-bit slots](docs/stream.md#phase-4-buffered-qualification). Three full muted runs and three early Stops with Live wheel, buttons and mirror reads passed after correcting a FIFO underrun. Worst measured refill 2.265 ms, minimum sampled FIFO nine words, stack watermark 3,292/4,096 bytes. OLED ACK traffic and physical wheel transitions during TX were emulated.
- [x] **3B — DMA mapping offline.** [Controller and stock evidence](docs/dma-audit.md) identify DMAC1 request 2, preferred channel 5 and a 256-word direct transfer per block.
- [x] **3B — Headless buffered Bench renderer.** [All ten waveforms](docs/stream.md#muted-bench-waveform-matrix) with gaps and contiguous transitions. Six full runs and six early Stops matched the reference hashes on HW 1.0.0. Zero underruns, maximum refill 2.343 ms, minimum sampled FIFO 12 words. Verified editor restored.
- [x] **3B — Headless periodic edits and pause/resume.** [Three completions and three Stops while paused](docs/stream.md#muted-live-edits-and-pause) matched host replay under Live load. Zero underruns, maximum refill 2.207 ms, minimum sampled FIFO 12 words. The diagnostic stays muted and bounded to two seconds.
- [x] **3B — Read-only USB Loader handoff.** [Three identical snapshots](docs/dma-audit.md#usb-loader-handoff) on HW 1.0.0. Both relevant clock gates open and resets released. DMAC1 disabled, all channels idle and I²S1 requests off. No DMA programming.
- [ ] **3B — Remaining qualification.** Measure physical input under load. Defer active OLED timing until replacement hardware. Verify DMA ownership across supported boots, scratch visibility, rearm deadlines, halt and fault recovery before replacing polled TX.
- [ ] **3E and 3F — Suite and qualification.** Measure both channels, isolation, idle DC, transients, gain and return to silence. Compare the reference captures, −30/−24/−18 dB levels, 100 Hz/1 kHz/10 kHz tones, noise, other waves and sweeps. Document repeatability, RAM, timing, power, load limits and fault recovery before longer playback or listening tests.
- [ ] **Bench Test on the Nano.** Measure both channels against the simulator, verify early Stop and confirm automatic remute and shutdown after a full run.

**Done when** each tool works on battery without a Mac, matches its reference signal within documented tolerances, and supports live edits, fades and stop without underruns or a frozen UI. Verify sustained playback beyond the three-second diagnostic and log timing and memory headroom.

### 5. Integrate Music into Home — physical FAT32 browsing verified

**Offline progress.** The [simulator](docs/music.md) now boots into Music. The [board player](docs/board-library.md#standalone-player) exercises browsing, metadata and WAV playback on modeled media. See [integration tests and scan measurements](docs/phase5.md) and the [memory budget](docs/player-budget.md). **HW 1.0.0.** Native Home → Music → Folders mounted the owner’s 128 GB FAT32 card, browsed nested long names and multiple pages, detected removal and reopened the card on Retry. The owner confirmed ECHO01 on a scope. Live showed pause, resume, volume feedback, skip, automatic advance to ECHO02 and timed final shutdown. The [recursive WAV catalog](docs/phase5.md#recursive-catalog) now has a 32-record and 1,024-byte text budget. Its linked Thumb tests cover a nested WAV beyond the first page. On the owner’s card, Live showed the first directory at 379 ms after opening Folders and ECHO01 at 622 ms. The [first complete catalog observation](docs/phase5.md#first-physical-scan-with-the-recursive-catalog) came 1,636 ms after opening Music. The [queue build](docs/phase5.md#queue-and-usb-ordering-build-on-hw-100) completed the same scan within 1,592 ms. Cross-folder playback passed linked Thumb replay. Physical playback on this revision, card removal during audio, electrical measurements and sustained Live reliability remain open. The installed WAV build skipped 670 FLAC and 133 MP3 files on that card. See [physical measurements](docs/phase5.md).

#### 5A. Boot and controls

- [x] Boot Nano into Home with Music first. Check Music, Sine Tone, Screen Timeout and return to Home through Live.
- [x] Connect Music to the library browser with Folders selected on first entry. Preserve the last selection, card status, retry and Back. Back at the root returns to Home with Music selected.
- [ ] Test the proposed controls below on the small OLED, in the simulator and through Live. Keep the current folder, highlighted track and playing track separate. Show the active knob function and a brief volume readout.

| Screen | Turn red knob | Click / hold knob | Play and rocker |
|---|---|---|---|
| Library or folder | Move selection | Open group or play track / Back restores parent cursor | Play opens active session or starts highlighted track if idle, rocker pages lists |
| Now Playing, including paused | Adjust music volume | Browse without stopping / Stop and return to track | Play pauses or resumes, rocker skips within the selected list |

While browsing, clicking the active track returns to **Now Playing**. Clicking another track replaces playback. Returning to Now Playing restores volume control immediately. Clamp and ramp volume, start conservatively and keep music volume independent of bench level. Verify that browsing, wake and track changes never cause a gain jump.

#### 5B. First playable file and scan performance

- [ ] Bring up [read-only SD](docs/sd.md) and [FAT32](docs/fat.md) on the Nano. Page through the requested directory first, including folders beyond the current 64-entry listing. Show usable names, support FAT long names with 8.3 fallback and preserve selection as results arrive. Start a selected file before library indexing finishes. Measure file-chain validation as part of startup.
- [ ] Replace blocking enumeration with resumable, bounded directory and tag reads. Prioritize Stop, refills, input, Live and visible pages. Show indexing progress and partial results. Cancel on removal and discard stale results on remount. Serve cached pages during playback. Before fetching new pages, refactor the stream’s exclusive volume borrow so one scheduler can interleave reads without starving refills. Run background scans during playback only when worst-case SD latency fits the measured spare time. Otherwise suspend indexing and resume after Stop.
- [ ] Benchmark cold boot, repeat entry and changed cards with small, large, deeply nested and fragmented libraries. Record time to interactive browser, first selectable file, first PCM after Play, full scan, worst input and Stop latency, underruns and peak RAM. Compare against stock on identical media where available. Proposed targets after mount are a first usable page within 1 second and input feedback within 100 ms. Verify that adding unrelated albums does not delay first play.

#### 5C. Browse by metadata

- [x] Open the shared Library on **Folders**, **Files**, **Artists** and **Albums**. Use Home-style dots, icons and chevrons. Folders opens SD Card on Nano or Local Folder in the simulator. The other views use the background index. Keep errors and retry actions visible without persistent control hints.
- [ ] When an internal music volume is available, add it to Folders and merge its tracks into the indexed views. The current Nano exposes only SD music.

- [ ] Offer **Artists → Albums → Tracks**, **Albums → Tracks**, **Files** and **Folders**. Sort albums by disc and track number, then title. Distinguish same-named albums by album artist and duplicate titles by path. Keep untagged music accessible under Unknown Artist or Unknown Album with a filename fallback.
- [ ] Parse bounded WAV RIFF INFO tags first. Test missing, malformed and oversized tags, compilations and duplicate names. Budget the index alongside the [linked player](docs/player-size.md), buffers, stack, display and Live. Define and test a supported library size. Keep Folders usable if the index fills. Reuse the in-memory index across visits. Evaluate a validated, versioned cache for repeat boots against measured scan times while keeping the card read-only.

#### 5D. Sustained playback on the Nano

- [ ] Stream 48 kHz stereo PCM16 WAV through objective 4’s buffers. Test pause, resume, skip, automatic advance in the chosen album or folder, final Stop and browsing during playback. Keep play order stable while indexing. Flush queued audio on Stop, corrupt input or removal and recover after reinsertion without rebooting.
- [x] Build and replay the [96 KiB FLAC candidate](docs/board-library.md#native-flac-firmware). It browses SD files, reads bounded Vorbis comments and plays stereo 16/24-bit FLAC at 44.1 or 48 kHz through the 48 kHz PCM16 output. The mixed catalog still holds 32 records. Use Folders for larger collections.
- [ ] Qualify the expanded memory ranges and sustained FLAC playback on the Nano. Measure SD latency, decoding speed, stack use and control response under Live load, including high-bitrate 24-bit tracks. Repeat on the same SD track with the integrated player and record the PCM reserve over time.

**December 19 initial offline results.** With the updated Library, menu64 has 1,716 bytes left before its retained page. The FLAC build uses 68,612 bytes before its 4 KiB proof page, leaving 25,596 bytes free in menu96-flac. It adds a 71 KiB workspace. Peak observed CD replay stack use was 3,560 of 4,096 bytes. Both pinned loaders reached Reset in replay. The 640 kbit/s CD test matched all 62,416 output frames with 1.1 ms of modeled SD delay per active read. Stop during a 3.15 ms modeled read took 3.71 ms from USB report to acknowledgement. Physical playback timing and ownership of the FLAC decoder workspace remain unverified.

**December 19 hardware check.** Installed menu96-flac on the Nano. Full primary readback matched `adabe6a2…` and the secondary matched stock 1.6.0 before and after. Live returned on the same USB port after two resets. Home, DAC identity, the high execution page and the original 16 KiB scratch proof passed. Music → Files showed a FLAC row from the owner's SD card. No playback was started. Local evidence is in `target/deploy/slots-xl_jxn11/`.

**December 19 FLAC retest.** The first SD track failed after 231 queued frames with I²S underrun 35 and cleanup unconfirmed (163). The revised build services I²S during resampling and decoding, reads SD data in bounded bursts and optimizes the board library for speed. It uses 78,708 bytes before the proof page, leaving 15,500 bytes. The revised Cortex-M3 timing model matched 62,416 frames with a maximum 257.5 µs service gap and 3,800 of 4,096 stack bytes used.

**96 KiB retest result.** The revised primary matched `6d5e125a…` and the secondary remained stock. With headphones and speakers disconnected, the same track reached 31,207 frames (0.65 s) before the PCM ring emptied (41). Minimum TX level was seven words, maximum refill 6,158 µs, codec fault zero and timed shutdown one. Media status 2 also covers a PCM error during refill. It does not isolate an SD fault. This run triggered audio lockout. See local `target/deploy/slots-6de88a5j/short-test.log`.

**Done when** a cold Nano can find and play a track by folder before a large scan completes, then find the same track by artist and album. Demonstrate volume, browse, skip and Stop under OLED and Live load with zero underruns. Publish the scan timings, control checks and recovery results on hardware. Carry the same library and playback workload into objective 6 endurance tests.

### 6. Make it a dependable standalone device — open

Integrate [battery and power policy](docs/power.md), display timeout, charging behavior, low-battery shutdown, USB attach/detach and restart. Establish a supported installation and restore procedure, a USB identity suitable for distribution and clear compatibility limits.

**Done when** the same native build passes a documented battery and USB endurance run, shuts down cleanly during playback, survives repeated power cycles and has a demonstrated recovery procedure for failed startup. Publish reproducible build, verification, installation and rollback instructions with the results.

## Execution order and handoff

Preserve the objective 2 and 3 regression checks. Use one audio engine for objectives 4 and 5. Require all six objectives and the outstanding electrical qualification for the proposed first standalone release.

**Next task.** Repeat native rate switching on battery and across cold boots. Stress Stop, restart, CAL retirement and Loader recovery on more cards and tracks. Record the [electrical measurements](docs/shutdown-v02.md#hardware-evidence-still-needed) before headphone qualification. Keep the working Loader path and defer OLED checks until replacement hardware arrives.

**DMA qualification in parallel.** Model a bounded DMAC1 memory-to-memory transfer from each PCM block to a disjoint guarded scratch region. Verify master addressing, memory ordering, channel-local masks and acknowledgement, stale completion, timeout and halt. Retain ownership on uncertain halt. Once the [offline gates](docs/dma-audit.md#verification-gates) pass, test both sources on the Nano with TX and analog output off. Recheck live ownership immediately before claiming any channel. Keep polled TX and the current analog limits. A supervised battery cold start remains separate.

**Shutdown decision.** Close the [missing completion investigation](docs/cs43131-research.md) for v0.2. Clean timed teardown passes the player policy. Keep strict bench diagnostics and lockouts. Reopen only with new evidence such as a restart failure, electrical anomaly, vendor guidance or erratum. [Lifecycle policy and measurements](docs/shutdown-v02.md)

At every handoff, update the current priority, check off completed work with an evidence link and replace the next task. If a new investigation cannot name the objective and the decision its result would change, defer it.
