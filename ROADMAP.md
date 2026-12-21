# OpenDAC firmware roadmap

**Goal.** Make the Echo Nano HW 1.0.0 a standalone music player first. Power on into Home, open Player, find a track and play it without a Mac or a full-card scan. Keep signal and measurement tools in the same menu. Both use the same native Rust audio engine and support OpenDAC Live.

**Previous integrated-player baseline.** The [installed player](docs/player-stop.md#sustained-sd-playback-result) sustained the same physical FLAC for 3:51.38 before a planned Back, with at least 93 ms of queued audio. The earlier builds ran dry after 8.73 and 9.29 seconds. A clean [timed shutdown](docs/shutdown-v02.md#v02-decision) is accepted for v0.2. Keep the jack empty for bench work. See [Phase 5 evidence](docs/phase5.md) for earlier trials. The owner confirmed the OLED is broken. Defer physical OLED checks until replacement hardware is available. Use an unloaded scope for output qualification.

Earlier checks include [wheel controls and output](docs/bench.md#owner-confirmation-before-the-64-kib-trial), six muted [headless buffered sine runs](docs/stream.md#nano-digital-measurements), 12 [waveform matrix runs](docs/stream.md#muted-bench-waveform-matrix) and six [edit and pause runs](docs/stream.md#muted-live-edits-and-pause). Play starts the selected signal tool directly. Three [USB Loader handoff captures](docs/dma-audit.md#usb-loader-handoff) showed no active DMA channels. Verify scratch visibility and safe channel release before any backend change.

## v0.2.0 audio engine epic

**v0.2.0 closeout.** The GitHub release scope is Virtual Nano assets for desktop and web. Physical flash promotion remains a follow-up. [Release scope and checks](docs/releases.md)

The downloadable player and website use `live-player`. CI builds and checks `audio-engine-output-irq` separately for the physical Nano. That image boots in Virtual Nano but produced no signal in the virtual SD playback test. The Virtual Nano cutover is planned for [v0.3.0](#v030-dual-core-virtual-nano-planned).

On Nano HW 1.0.0, the experimental `05b07a8` install was verified. The volume-zero, digital-only “Here” control check passed. In a separate listening check with NTC1 mode 2 confirmed, the owner said “it sounds great!” after selecting “Here” on the device. No electrical measurements were taken for the listening check. Formal hardware qualification remains open. [Install, control and listening evidence](docs/audio-engine.md#bench-install-and-listening)

The starting point was experimental `live-native-full` at `5db519e` (f15, 152 KiB RX with 580 bytes free before the proof page). The owner heard repetitive crackle on Mumford's “01. Here” (96 kHz PCM24 FLAC, local `target/here/here.flac`). The local replay matched all 18,350,080 frames against FFmpeg at the modeled DMA boundary. Independent wire continuity on this track remains unmeasured. Earlier d7/d8 captures included roughly 444 µs main-service gaps against at most about 167 µs of FIFO at 96 kHz. One d8 silent-start capture implied about 95,923 frames/s from DMA completion cadence. An independent LRCK measurement is still needed. These observations motivate separate tests of DMA handoff, data starvation and clock accuracy. The FIFO reserve at a block boundary can be smaller than its full depth. [Trial evidence](docs/native-trials.md) · [Experimental build](docs/native-player-build.md) · [Model](docs/native-pipeline.md)

### Baseline and post-v0.2.0 follow-ups

- [x] **1. Freeze the comparison.** Retain the f15 ELF, candidate, hashes, linked size and playback logs. Retain the separate verified v0.1.1 distribution artifact and the release build entry points. Record the fixture identity, rate, precision, frame count and independent PCM reference for “Here” and the existing 88.2/96 kHz recordings. Reproduce the current direct-DMA handoff in a timed model with delayed Core A service. Record serializer underruns, DMA boundary timing and source reserve as independent signals. Use a diagnostic build for expensive instrumentation and document the differences from the full candidate. [Pinned baseline and timing evidence](docs/audio-baseline.md) · [Paced DMA replay](docs/audio-continuity.md)
- [ ] **2. Qualify autonomous TX.** Model a hardware-managed next-block transfer using the controller's verified chaining behavior. Require a bounded queue in DMA-visible memory with immutable reachable blocks, exact valid-frame counts, ordered publication and explicit retirement. Start with an immutable finite linked list on isolated output. The candidate for continuous playback is a forward chain with a bounded silent terminator. Append only by publishing the next pointer of a sufficiently distant prepared descriptor after staging the new block and applying the required memory ordering. Qualify descriptor visibility, controller prefetch, publication deadline, exact retirement and stale-replay prevention before enabling live append or reuse. Test delayed CPU service, queue wrap, stale and duplicate events, publication races, producer starvation, EOF tails and abort at every ownership boundary. Model the FIFO and request pacing as well as DMA completion. Retain the direct and polled paths for baseline and recovery builds during qualification. A CPU rearm at every block, including via IRQ, leaves the autonomous handoff gate open.
- [ ] **3. Migrate sources against one PCM contract.** In parallel with the transport model, test source adapters and define one documented signed stereo sample scale that preserves source precision. Carry a fixed session rate, valid-frame count and a stream generation. Apply volume and slot packing at the sink. Core A supplies bounded compressed input over the Core B mailbox. Route supported FLAC16 and FLAC24 through one worker and preserve native 44.1/48/88.2/96 kHz wherever the decoder accepts the combination. Move MP3 decode to Core B with the existing Layer III decoder, preserving CRC, reservoir state, mono duplication, VBR, gapless trimming and navigation. Inventory accepted MP3 rates (8–48 kHz across MPEG-1/2/2.5) and prove a SoC and DAC clock plan for each distinct rate before enabling native output. Keep an explicit, verified conversion path for rates the hardware cannot clock natively. Route supported WAV from Core A into the same PCM sink with the same depth and rate checks. Preserve present WAV compatibility until its native cases pass. Adapt the existing 48 kHz stereo PCM16 USB DAC only after proving host packet pacing, clock drift handling and bounded queue behavior. Preserve its current path as an explicit compatibility exception if those checks stay open. Keep USB File read-only and retain Live Control exclusivity. Exercise Tools against the PCM sink after local playback is stable, with existing tool limits and shutdown policy. [MP3 support](docs/board-mp3.md) · [USB modes](docs/usb-modes.md) · [Clock plan](docs/playback-clocks.md)
- [ ] **4. Integrate and qualify the full candidate.** Combine stages 2 and 3 in the offline candidate after their ownership and PCM contracts pass independently in the model. Link the same feature set and run the full matrix below. Record any remaining source-specific path with its supported formats, tests and reason. Budget changes before integration. The 580-byte f15 RX margin is the starting budget. Reuse one output arena and mutually exclusive decoder workspaces where their lifetimes permit it. Account for descriptors, payloads, rings, CAL code mirror, both stacks and pinned memory during fault recovery. Audit RX, proof page, SYSRAM and HIGHRAM ranges, alignment, DMA addressability, stack high-water and worst-case simultaneous residency. Require positive verified RX and stack margin under stress, unchanged reservation boundaries unless separately qualified, both pinned Loader replays and candidate-to-ELF identity. Keep full diagnostics in a separate image where necessary. [Linked memory budget](docs/player-budget.md)
- [ ] **5. Qualify hardware, then promote.** Start with isolated, muted tests on HW 1.0.0 and preserve verified Loader return and backup readback. Prove the finite chain, then test publication and retirement before enabling live append for actual PCM. Measure continuous delivery, clocks and recovery under concurrent load on the full candidate. Advance to unloaded two-channel scope qualification with the jack empty of headphones and speakers, per the existing electrical limits. After the physical and regression gates pass, review the engine for physical flash promotion. For Virtual Nano releases, verify packaging, artifact checksums, desktop/browser boot and import, and OpenDAC.io artifact identity. Keep the old release artifact, its build entry points and rollback available throughout migration. [Shutdown qualification](docs/shutdown-v02.md) · [Recovery](docs/recovery.md) · [Release checks](docs/releases.md)
- [x] **Address reported navigation skipping.** Offline replay reproduced the five-row rocker jumps and verified the single-row fix slated for [v0.2.1](#v021-navigation). Physical rocker and WebHID runtime retesting remain open. [Navigation evidence](docs/top-button-navigation.md)

### Implementation evidence

These runs record the earlier development profiles. The `--engine`, `--full` and `--engine-irq` flags below refer to the historical native-player script. [v0.2.2 script](https://github.com/jgennari/OpenDAC/blob/v0.2.2/scripts/native-player.sh) · [Current hardware recipe](docs/native-player-build.md)

- [x] **Finite linked TX in the model.** A single arm crossed two 600 µs Core A pauses at 96 kHz and emitted every expected stereo frame and the zero tail. Direct rearm underruns under either pause with a successor already queued. The isolated TXL2 monitor has its own linked ELF replay. [Paced DMA replay](docs/audio-continuity.md) · [Finite chain contract](docs/dma-chain.md) · [TXL2 bench](docs/dma-linked-bench.md)
- [x] **Finite TXL2 register retirement on hardware.** With both pad routes disconnected, the corrected TXL2 monitor reported one terminal event and restored the route at 88.2 and 96 kHz, then repeated cleanly at 96 and 88.2 kHz after reboot. The earlier 88.2 kHz deadline snapshot showed a disabled channel at the end of the silent tail with the DMAC FIFO-empty bit low. Independent wire data, LRCK/BCLK and physical fault recovery remain open. [Physical TXL2 results](docs/dma-linked-bench.md#physical-882-and-96-khz-register-results)
- [x] **Fixed-successor TXR2 IRQ handoff on hardware.** On the same isolated fixture, the standalone monitor reported two retirements, clean stop and route restoration at both rates. IRQ entry to confirmed rearm took 19.0 µs at both rates, inside the two-window bench's 25 µs rearm limit. Independent wire capture and sustained streaming with repeated publication under load remain open. [Physical TXR2 results](docs/dma-rolling-bench.md#physical-882-and-96-khz-register-results)
- [x] **Local source routing and offline package.** The opt-in `--engine` menu routes supported FLAC16/24 and MP3 to Core B and 48 kHz stereo PCM16 WAV to the same renderer from Core A. MP3 duration uses trimmed tag counts or a CBR estimate, and active browsing serializes SD reads with playback. The tested engine package left 4,880 bytes before the proof page. Legacy `--full` left 424 bytes and pinned f15 left 580 bytes. The two profiles under test passed the linked-memory audit, two saved Loader replays and candidate identity checks. Linked replays covered seven admission and teardown cases, MP3 and WAV through EOF, plus FLAC16 EOF and WAV Back in the admission run. The experimental engine boots digital-only and uses direct DMA. [Linked verification](docs/engine-verification.md)
- [x] **Opt-in IRQ package and offline Stop regression.** `--engine-irq` uses IRQ rearm between finite DMA lists for digital-only 88.2/96 kHz FLAC. On the original package, physical 96 kHz “Here” Back faulted at 524,160 credited frames with zero reported underflows (NTV1 phase 6, fault 11, shutdown error 11, render detail `0x0300`). The bounded natural-retirement fix passed linked offline Here Back and 88.2/96 kHz EOF. [Failure replay and fix](docs/audio-engine.md#irq-engine-and-here-back-regression)
- [x] **Verify the IRQ Stop fix on hardware in digital-only mode.** The verified `3242705` install passed short and sustained Back tests at both rates, pause then Back, pause/resume, three varied Back timings, active Library browsing and same-boot restarts. Two full plays each of 96 kHz “Here,” the 88.2 kHz reference and 96 kHz “Anchor” reached their exact reported totals. All completed at NTV1 phase 4 with zero faults, underflows or shutdown errors. [Same-boot test evidence](docs/audio-engine.md#same-boot-hardware-results)
- [x] **Observe mixed-rate auto-advance and short direct-DMA playback on hardware.** “Malibu” advanced automatically from 96 kHz IRQ DMA to “Sigh No More” at 44.1 kHz on direct DMA. Polling missed the exact source EOF. The same boot passed five seconds of playback followed by clean Back and idle for 44.1/48 kHz FLAC, 44.1 kHz MP3 and 48 kHz PCM16 WAV. [Same-boot test evidence](docs/audio-engine.md#same-boot-hardware-results)

### Ownership and acceptance

- **Session and teardown.** Core A owns source admission, DAC mute and shutdown, clocks, DMA configuration and recovery. Change rate only after retiring the previous transport in isolation, then verify the SoC and DAC rate and prefill before unmuting. Core B owns compressed decode and its workspace until it acknowledges retirement or Core A confirms qualified reset and quiescence. DMA advances queued blocks without CPU service at the boundary. Its driver owns event acknowledgement and identifies the last descriptor and payload the controller can still access. Stop, skip, removal, fault and USB changes cancel new work, mute, bound DMA halt and FIFO clear, retire the worker when present, then release shared storage and restore clocks. Preserve silent TX and its clocks for any codec shutdown step that requires them. Keep DMA clocks and storage reserved through uncertain halt. Quarantine on failed halt or retirement and retain first-fault and cleanup details. At natural EOF, drain the final valid PCM and the required silence before stopping TX. Preserve clean timed shutdown for normal playback, strict bench diagnostics and existing lockouts.
- **Offline gate.** Verify exact valid-frame counts and source order through the DMA boundary for FLAC16/24 and WAV with no lost, repeated or padded samples in the reported source count. Compare native FLAC/WAV slots to independent PCM at the selected precision. Check MP3 against the existing alignment and sample error expectations and exercise the bitrate, rate and channel matrix. Verify pause/resume, Stop during prefill and transfer, skip, mixed-rate auto advance, Live load, populated catalog navigation, card removal/reinsertion, USB modes, Tools and Loader return. Inject stale completion, stop timeout, missed producer deadlines and failed worker retirement. Require the documented mute and lockout outcome with no reachable storage reused. Inject at least a 500 µs Core A gap straddling a 96 kHz DMA boundary while enough ordered PCM is already queued. Exercise longer SD stalls up to the selected reserve and verify deterministic fault handling beyond it. Measure ready-audio reserve separately from DMA and TX service.
- **Nano digital gate.** Across at least two full plays each of “Here” and the prior 88.2/96 kHz references, measure LRCK and BCLK on a hardware timebase through startup, steady playback and rate changes. Confirm 64 BCLK per frame and measure nominal rate within a tolerance set from the reference clock and instrument uncertainty before the trial. Record measured error in ppm so about 95,923 frames/s cannot pass as 96 kHz by rounding or the startup cadence check alone. Capture block-boundary timing and sampled I²S data under SD, catalog/input and Live stress. Require zero missed boundaries, repeats, TX underruns, source underflows and unexplained frame-count discrepancies. Reserve at the worst observed producer and publication gaps must stay positive in the same run. Report minimum queued-audio time, maximum producer gap, effective service margin, FIFO/DMAC status and test duration. Exercise sustained MP3, FLAC16 and WAV, live USB DAC startup/drift when using the shared path, mixed-rate transitions, Stop, removal and repeated restarts. Verify battery cold start and both Loader recovery paths separately under supervised conditions. A firmware counter or successful modeled run alone cannot establish wire continuity.
- **Analog and device gate.** Check both unloaded channels for repeatable output, crackle, transients at startup and Stop, and residual DC and idle power against the existing electrical qualification. Log clean timed teardown and the following restart independently. Preserve headless Live wheel, input and framebuffer checks. Defer physical OLED checks until replacement hardware and keep headphone qualification subject to the electrical criteria. [Electrical criteria](docs/analog-evidence.md) · [Lifecycle evidence](docs/shutdown-v02.md)
- **Scope.** Preserve existing codec, UI, library and USB behavior. Leave broader metadata indexing, new formats, physical OLED repair and wider platform support under their existing objectives. Mark a gate complete only with linked evidence for the corresponding build and test category.

## v0.2.1 navigation

In the standalone Music browser, each Previous or Next top-button tap steps one row, including across FAT page boundaries. Now Playing keeps Previous and Next as track skips. The linked firmware prototype traversed all 12 fixture rows in both directions, clamped at the ends and returned to the parent on a wheel hold. This is the offline verification for the v0.2.1 fix. [Top-button navigation](docs/top-button-navigation.md)

## v0.2.2 Library lists

Show up to four rows at a time in the standalone Library. Keep one-entry rocker and wheel movement across display groups and loaded windows. Long selected labels scroll after a short delay. [Library navigation](docs/music.md#library-navigation)

Linked firmware tests cover partial pages, scrolling, one-step navigation across folder pages, catalog browsing during playback and returning to Now Playing. Live verification reads the row marked by the cursor. Local builds left 988 bytes free in the 64 KiB menu, 11,240 bytes in Virtual Nano's player and 232 bytes in the hardware IRQ player before their respective proof pages. The release distributes the desktop and web Virtual Nano builds. Physical controls and display timing still need a device retest. [Release checks](docs/releases.md)

## v0.2.3 cleanup

The cleanup retires 29 Thumb configurations. The active builds are `live-player` for Virtual Nano releases and `audio-engine-output-irq` for the physical bench. Both use the shared shipping menu and Library renderer. Preserve historical evidence, supported emulator imports, and exact saved recovery assets. The IRQ player still requires physical qualification before flash promotion. [Build map](docs/build-map.md) · [Recovery evidence](docs/recovery.md)

The cross-folder playback replay exposed a 24-byte stack overrun on the saved v0.2.2 Virtual Nano image. Draining discarded USB alternate-endpoint packets directly while SD owns the UI addressed the overrun. The recorded fixed replay used 4,064 of 4,096 stack bytes. CI exercises this scenario against the linked Virtual Nano player. [Queue replay](board/hello/live_queue_verify.py)

The cleanup removes the manual GitHub Pages workflow. The tagged release workflow continues to publish GitHub Release assets and update OpenDAC.io through Cloudflare. [Release procedure](docs/releases.md)

## v0.2.4 Now Playing

Use the full top row for the track title and scroll long titles after a short delay. Show the detected audio format, with bit depth for FLAC and PCM bitrate for WAV, alongside the animated playback bars or pause symbol. Keep elapsed time, duration, progress and brief volume feedback on the 128 × 32 display. Physical display and controls still need a retest. [Now Playing guide](docs/music.md#now-playing)

## v0.2.5 hardware IRQ build

Use `menu192-native` (192 KiB) for the hardware IRQ bench default and `menu152-player` (152 KiB) for Virtual Nano builds and release packaging. Preserve the pinned RX152 restore pair and the existing RX192 deployment receipt chain. [Build map](docs/build-map.md) · [Deployment and rollback](docs/deploy.md)

The isolated RX192 IRQ spike passed linked layout checks, both saved Loader replays, physical install with full slot readback, and a no-write Live → Loader → Live round trip. The v0.2.5 build reproduced the installed candidate byte for byte. Two brief 96 kHz codec IRQ plays passed Stop and same-boot restart on the existing image. Battery cold boot, independent button entry to Loader, sustained playback and fault recovery remain open before physical promotion. [Spike evidence](docs/firmware-size.md#isolated-rx192-irq-spike) · [Physical qualification](docs/deploy.md#rx192-physical-qualification)

## v0.2.6 headphone output and volume (implemented)

The v0.2.5 player booted digital-only and needed a Live command to select codec IRQ output. It applied linear software gain to PCM and used a fixed −18 dB codec setting during playback. The muted setup used −60 dB.

- [x] Standard hardware boots idle and muted with codec IRQ route 2 selected. Play uses the headphone output without a Live command. NTC1 retains queries and idle requests for route 2. Earlier non-IRQ builds and archived deployment receipts remain supported. The private gain-sweep image retains the earlier route controls and compensated curve for reproducing bench captures.
- [x] Direct and linked IRQ DMA carry unity PCM. The wheel sets both CS43131 channels in equal dB steps rounded to 0.5 dB from −72.5 dB at 1% to 0 dB at 100%. Zero mutes. The player keeps the quiet 15% session start, user volume limit, ramp and fault protection. [Player behavior and replay history](docs/native-player-build.md#v026-validation)
- [x] Complete the unloaded full-scale bench test. With the private NTG2 image and `FULL01`, the two-channel estimates were about 235/234 mV AC RMS at −12.5 dB. The captures tracked approximately 2 dB steps and reached 992/986 mV at 0 dB with no visible clipping. This is unloaded bench evidence from the private image. [Capture details](docs/measure-tone.md#unloaded-full-scale-pcm-results)

### Hardware follow-ups

- [ ] Verify scope scaling, timing and physical left/right assignment. Repeat with representative dummy loads and compare stock and v0.2.5 on the same unit with the same fixture and scope settings. Record channel balance, noise, DC offset, distortion, clipping and startup and Stop transients.
- [x] Install the standard v0.2.6 image and verify both full flash readbacks. The Nano returned to Player Home idle on route 2. [Install record](docs/deploy.md#rx192-physical-qualification)
- [ ] Check headphone playback after USB reset and battery cold boot, same-boot rate changes, sustained playback and fault recovery. The archived RX192 spike and v0.2.5 playback logs document earlier images. [Physical evidence and recovery](docs/deploy.md#rx192-physical-qualification)

## v0.2.7 headphone unmute regression

Implementation and verification are complete on `main` firmware `98feb5a`. The release is unpublished. The verified local distribution build took 720 s versus 1,520 s for v0.2.6.

On v0.2.6 hardware, Mumford & Sons’ “01. Here” (96 kHz FLAC) reported Audio Error with and without the desktop Live app polling. Both attempts ended with NTV1 fault 63, 126 DMA submissions, zero completed source frames and zero underruns. At 0% volume the track advanced through 136,800 frames. Raising the wheel to 1% reproduced fault 63. Cleanup succeeded.

- [x] Distinguish the whole-update deadline from a per-edge timer failure in NTV1 word 13. Both paths retain fault 63. The detail records the elapsed time and failing transfer, or the elapsed time of the first successful unmute. [Telemetry layout](docs/native-player-build.md#codec-update-detail)
- [x] Allow 30 ms for verified unmute and keep the 15 ms budget for steady updates and emergency mute. Keep PCM silent until gain and unmute readbacks succeed. [Unmute timing](docs/native-player-build.md#v027-unmute-timing)
- [x] Resolve the hardware Clippy `derivable_impls` lint by deriving `Default` for `OutputMode`. Standard hardware selects codec IRQ route 2 and the private `bench-gain` build selects digital-only route 1.
- [x] Fan out CI checks after fast lint and reuse the same linked Virtual Nano ELF for replay, endurance and release packaging. Run independent local verification groups in parallel. [Build map](docs/build-map.md#v027-ci-scheduling)
- [x] Add opt-in `--reuse-hardware-replay` to standard IRQ installs. Reuse results only when the local verified bundle receipt matches the ELF, replay inputs and tools. [Deployment procedure](docs/deploy.md#reuse-local-hardware-replays)
- [x] Verify delayed unmute, bounded failure, emergency mute and cleanup in linked replay. [Replay results](docs/native-player-build.md#v027-unmute-timing)
- [x] Verify a fresh 15% start of “01. Here” with no Live polling for the first 1.5 s, the 0% to 1% transition, and a same-boot restart at 1% with Live polling. Frames advanced with zero faults and underruns. Both Stops were clean. The bench returned to 15% and Player Home. [Bench record](docs/deploy.md#rx192-physical-qualification)

## v0.3.0 dual-core Virtual Nano (planned)

Ship the same `audio-engine-output-irq` RX bytes for desktop Virtual Nano and OpenDAC.io, using the shared Rust simulator in native and WebAssembly builds. The binary must run its own Core A player and Core B decoders against virtual SD and produce audible host playback. The spike confirmed binary identity and reproduced the silent playback failure, then ran the guest through CAL readiness in an isolated prototype. [Dual-core engineering spike](docs/virtual-nano-dual-core.md)

- [ ] **1. CAL execution and virtual time (3–5 engineer-days).** Start actual Core B firmware on guest reset release, with shared SRAM and the staged RX mirror, per-core SysTick and coherent scheduling. Verify real mailbox requests and PCM publication, CAL reset and same-boot restart.
- [ ] **2. Digital playback and IRQ (5–8 engineer-days).** Implement request-paced DMAC1, native-rate I²S1 and Cortex-M exception entry and return. Compare guest wire PCM with independent references for admitted FLAC, MP3 and WAV. Cover 44.1/48 kHz direct DMA and 88.2/96 kHz linked IRQ playback, exact frame order and counts, paced SD contention, EOF, Back, Pause and restart. Verify clean retirement or mute and quarantine on injected faults.
- [ ] **3. Audible host playback (4–6 engineer-days).** Verify the standard build boots on NTC1 mode 2 and exercise idle route 2 and route rejection through emulated Live EP0. Exercise codec startup mute and shutdown. Verify stereo audio at the expected pitch and duration on desktop and web, with silence on Stop and focus loss.
- [ ] **4. Real-time qualification and release cutover (3–6 engineer-days).** Prove one RX digest across the linked build, release archive and staged website. Pass sustained playback and audio-queue checks on named desktop and browser targets with responsive controls. Run boot, import, local-file playback, restart and rollback tests. Switch the public player once these gates pass and retain prior builds for import and rollback. Physical flash promotion remains under the existing hardware qualification gates. [Release checks](docs/releases.md)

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
- [x] Install the [100 ms bench build](docs/bench.md#timed-shutdown), verify idle startup and observe the [Live channel preset on one scope input](docs/bench.md#nano-live-bench-acceptance).

### 4. Deliver the pocket audio lab — local bench working, streaming and electrical qualification open

Connect the [shared signal engine](docs/audio.md) to continuous [board playback](docs/stream.md). Support sine, other waveforms, noise, sweeps, pitch and stereo checks. Make local controls and Live agree on play state, level, frequency and channel routing.

#### Native audio integration plan

Keep the original 3A–3F labels for traceability. The remaining tool and electrical checks build on the completed Live bench phase. The [audio-engine follow-ups](#baseline-and-post-v020-follow-ups) track the shared transport and source migration. Preserve diagnostic images, stock backups, Loader return and original captures.

- [x] **3D — Offline local and Live controls.** [Emulated wheel, mirror and PCM](docs/bench.md#phase-4-offline-evidence) cover the shared editor, 1 kHz reference, level, routing, waveform, pitch, arm expiry and Stop.
- [x] **3B — Offline buffering.** Forty plans (historical source: `board/tests/diagnostic_stream.rs`) exercise two 128-frame buffers with UI and Live traffic. The target still uses polled TX.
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
- [ ] **3B — Remaining qualification.** Measure physical input under load. Defer active OLED timing until replacement hardware. Carry DMA ownership across supported boots, scratch visibility, autonomous handoff, halt and fault recovery into the v0.2.0 epic before moving Tools to the shared output.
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

Preserve the objective 2 and 3 regression checks. Follow the [audio-engine follow-ups](#baseline-and-post-v020-follow-ups) for engine migration and hardware qualification. Require all six objectives and the outstanding electrical qualification for the proposed first standalone release.

**Post-v0.2.0 work.** Exercise active SD removal, reinsertion and same-boot playback recovery, then extend the short direct-DMA checks to sustained playback and EOF. Map accessible HW 1.0.0 I²S probe points, ground and voltage domain before connecting internal probes. Capture independently timed LRCK, BCLK and stereo PCM at both high rates on TXL2, TXR2 and the integrated IRQ player. Check descriptor writeback, successor timing, halt and recovery, and measure continuity and reserve under SD, catalog and Live load. Qualify repeated publication and retirement before enabling autonomous TX in the menu. Physical flash promotion also requires the remaining format/control matrix, audible cold starts, unloaded electrical checks, battery cold boot and Loader recovery. Qualify real USB packet pacing and drift before sharing the PCM path with USB DAC. [Remaining engine qualification](docs/audio-engine.md#remaining-qualification)

**DMA qualification.** Before an autonomous TX trial, model bounded DMAC1 memory-to-memory copies from PCM and descriptor storage to disjoint guarded scratch. Verify master addressing, ordering, channel-local masks and acknowledgement, stale completion, timeout and halt. Retain ownership on uncertain halt. After the [offline gates](docs/dma-audit.md#verification-gates), qualify visibility on the Nano with TX and analog off, and recheck live ownership immediately before claiming the channel. The earlier finite silent TX trial remains baseline evidence for direct DMA.

**Shutdown decision.** Close the [missing completion investigation](docs/cs43131-research.md) for v0.2. Clean timed teardown passes the player policy. Keep strict bench diagnostics and lockouts. Reopen only with new evidence such as a restart failure, electrical anomaly, vendor guidance or erratum. [Lifecycle policy and measurements](docs/shutdown-v02.md)

At every handoff, update the current priority, check off completed work with an evidence link and replace the next task. If a new investigation cannot name the objective and the decision its result would change, defer it.
