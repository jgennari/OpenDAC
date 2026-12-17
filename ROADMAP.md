# EchoLab firmware roadmap

**Goal.** Make the Echo Nano HW 1.0.0 a standalone music player first. Power on into Home, open Music, find a track and play it without a Mac or a full-card scan. Keep signal and measurement tools in the same menu. Both use the same native Rust audio engine and support EchoLab Live.

**Current priority — one firmware for daily development.** The [64 KiB Home menu](docs/bench.md#direct-playback) is installed on HW 1.0.0 with Music first. See [Phase 5 evidence](docs/phase5.md) for the current size and hardware results. Play starts the selected signal tool directly. The owner confirmed [wheel controls and output](docs/bench.md#owner-confirmation-before-the-64-kib-trial) on an earlier build. The [headless buffered sine trial](docs/stream.md#nano-digital-measurements) passed six muted runs under Live load. The [shared Bench waveform matrix](docs/stream.md#muted-bench-waveform-matrix) passed 12 further muted runs. Six [muted edit and pause runs](docs/stream.md#muted-live-edits-and-pause) passed. Three [USB Loader handoff captures](docs/dma-audit.md#usb-loader-handoff) showed no active DMA channels. Verify scratch visibility and safe channel release before any backend change. The owner confirmed the OLED is broken. Defer all physical OLED checks until replacement hardware is available. Use an unloaded scope for output qualification. Play now starts a signal directly.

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

**Offline progress.** The [simulator](docs/music.md) now boots into Music. The [board player](docs/board-library.md#standalone-player) exercises browsing, metadata and WAV playback on modeled media. See [integration tests and scan measurements](docs/phase5.md) and the [memory budget](docs/player-budget.md). **HW 1.0.0.** Native Home → Music → Folders mounted the owner’s 128 GB FAT32 card, browsed nested long names and multiple pages, detected removal and reopened the card on Retry. The owner confirmed ECHO01 on a scope. Live showed pause, resume, volume feedback, skip, automatic advance to ECHO02 and timed final shutdown. The [recursive WAV catalog](docs/phase5.md#recursive-catalog) now has a 32-record and 1,024-byte text budget. Its linked Thumb tests cover a nested WAV beyond the first page. On the owner’s card, Live showed the first directory at 379 ms after opening Folders and ECHO01 at 622 ms. The [first complete catalog observation](docs/phase5.md#first-physical-scan-with-the-recursive-catalog) came 1,636 ms after opening Music. The [queue build](docs/phase5.md#queue-and-usb-ordering-build-on-hw-100) completed the same scan within 1,592 ms. Cross-folder playback passed linked Thumb replay. Physical playback on this revision, card removal during audio, electrical measurements and sustained Live reliability remain open. The 670 FLAC and 133 MP3 files are unsupported on the Nano. See [physical measurements](docs/phase5.md).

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

- [ ] Offer **Artists → Albums → Tracks**, **Albums → Tracks**, **All Tracks** and **Folders**. Sort albums by disc and track number, then title. Distinguish same-named albums by album artist and duplicate titles by path. Keep untagged music accessible under Unknown Artist or Unknown Album with a filename fallback.
- [ ] Parse bounded WAV RIFF INFO tags first. Test missing, malformed and oversized tags, compilations and duplicate names. Budget the index alongside the [linked player](docs/player-size.md), buffers, stack, display and Live. Define and test a supported library size. Keep Folders usable if the index fills. Reuse the in-memory index across visits. Evaluate a validated, versioned cache for repeat boots against measured scan times while keeping the card read-only.

#### 5D. Sustained playback on the Nano

- [ ] Stream 48 kHz stereo PCM16 WAV through objective 4’s buffers. Test pause, resume, skip, automatic advance in the chosen album or folder, final Stop and browsing during playback. Keep play order stable while indexing. Flush queued audio on Stop, corrupt input or removal and recover after reinsertion without rebooting.
- [ ] Measure FLAC and MP3 decode cost, tag support, image size and RAM before expanding the WAV baseline. Record supported formats and limits for release.

**Done when** a cold Nano can find and play a track by folder before a large scan completes, then find the same track by artist and album. Demonstrate volume, browse, skip and Stop under OLED and Live load with zero underruns. Publish the scan timings, control checks and recovery results on hardware. Carry the same library and playback workload into objective 6 endurance tests.

### 6. Make it a dependable standalone device — open

Integrate [battery and power policy](docs/power.md), display timeout, charging behavior, low-battery shutdown, USB attach/detach and restart. Establish a supported installation and restore procedure, a USB identity suitable for distribution and clear compatibility limits.

**Done when** the same native build passes a documented battery and USB endurance run, shuts down cleanly during playback, survives repeated power cycles and has a demonstrated recovery procedure for failed startup. Publish reproducible build, verification, installation and rollback instructions with the results.

## Execution order and handoff

Preserve the objective 2 and 3 regression checks. Use one audio engine for objectives 4 and 5. Require all six objectives and the outstanding electrical qualification for the proposed first standalone release.

**Next task.** Qualify physical WAV playback, concurrent Live controls, Stop, media errors and the metadata views on the same Home firmware. Keep the working Loader path and defer physical OLED checks until replacement hardware arrives.

**DMA qualification in parallel.** Model a bounded DMAC1 memory-to-memory transfer from each PCM block to a disjoint guarded scratch region. Verify master addressing, memory ordering, channel-local masks and acknowledgement, stale completion, timeout and halt. Retain ownership on uncertain halt. Once the [offline gates](docs/dma-audit.md#verification-gates) pass, test both sources on the Nano with TX and analog output off. Recheck live ownership immediately before claiming any channel. Keep polled TX and the current analog limits. A supervised battery cold start remains separate.

**Shutdown status.** The [research spike](docs/cs43131-research.md) found the same missing completion on a dual-CS43131 Echo Mini. The codec driver tracks [timed shutdown](docs/bench.md#experimental-timed-shutdown) separately from confirmed completion. The fallback still needs physical verification across a shutdown and restart.

**Parallel shutdown investigation.** The [sixth run](docs/rail-bench.md#sixth-physical-amplifier-run) still timed out after the clock and startup corrections. Seek [Cirrus guidance](docs/rail-bench.md#question-for-cirrus) on completion with external supplies and continuous mute. In parallel, look for independent clock and supply evidence. Another identical jack capture cannot resolve this. Keep the diagnostic fault latched. The first tone reproduced the timeout after successful unmute and remute. Analyze any saved capture before requesting more bench work. Verify the [2066 inverter candidate](docs/board-evidence.md#owner-photos-and-negative-supply-candidate) from a schematic or fully unpowered continuity map. Determine whether GPIO1.4 switches VIN, EN or a separate isolation device and whether regulated VOUT reaches VCP_FILT−. Check the positive rail, GPIO2.2, RESET and both jack paths against the [electrical criteria](docs/analog-evidence.md). Keep PDN_HP asserted pending verification.

At every handoff, update the current priority, check off completed work with an evidence link and replace the next task. If a new investigation cannot name the objective and the decision its result would change, defer it.
