# Stopping FLAC playback in Files

## What the other firmware tells us

[nanitecfw at e16fe09](https://github.com/maaraneasi/nanitecfw/tree/e16fe09008f05988db6a93b28335959c00c35bbf) patches FiiO firmware 3.0.0. Its [Stop hooks](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/play/hooks.txt#L20-L26) hand control back to the stock player. They expose no independent CS43131 shutdown sequence.

The useful distinction is in [get-PCM](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/play/gl.c#L127-L155). It counts waiting for the decoder separately from finding DMA idle while playback should be running. Its [FLAC chaining code](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/play/chain.c#L1-L23) uses a second core and two alternating PCM buffers. The [clock patch](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/patches/power_clocks.patch#L1-L19) models 96 MHz on core A and 288 MHz on core B for FLAC. These figures are simulated clock requests and results for that firmware. OpenDAC uses foreground I²S service on a nominal 48 MHz system core. See the [stock DMA analysis](../hardware/dma-audit.md) for ownership and timing constraints before changing that architecture.

## Why Back can run the FIFO dry

The [Nano retest](../history/player-v02.md#nano-retest) reported PCM 35, which means an asserted TX underrun flag or a zero FIFO level. PCM 41 identifies a separate problem, an empty active software queue. The last good report before Back had 3,056 queued stereo frames. That reserve can feed the hardware only when the CPU runs the pump.

A full 32-word FIFO holds 16 stereo frames at 48 kHz, or 333 µs. A partial FIFO has less time. [Slot::input](../../board/src/bin/menu/media.rs) used to restore the browser synchronously on Stop. In Files this calls [restore_catalog](../../board/src/library/player/folders.rs), which calls [restore_view](../../board/src/library/player/compact.rs). The index can compare titles up to 496 times for 32 rows while TX goes unserviced. A one-track Folders replay skips this work.

The fix saves the selected index during active Stop. [run_music](../../board/src/bin/menu.rs) drains the audio and returns from codec teardown before Slot::finish restores the browser. An idle Stop still restores immediately. Shutdown checks and audio lockout remain unchanged.

## Why 163 followed 35

The [route](../../board/src/bin/hello/ack/route.rs) returns error 35 before writing silence if TX remains faulted. [Serviced I²C](../../board/src/bin/hello/ack/id.rs) calls this route before each transaction. During [emergency shutdown](../../board/src/bin/hello/ack/id/rx/amp.rs) the sticky IRQ1 read cannot be retried blindly because the first attempt may have consumed the status. Persistent TX failure can therefore block the baseline reads before any I²C clock, even with a working bus. The receiver then withholds clock and pad changes, reports cleanup 26, and sets bit 7 on 35, producing 163.

An isolated host probe using stubbed registers reproduced the saved recovery bytes `01010000000000001a0000` with either a stuck TX underrun flag or a zero FIFO. This explains the zero completion polls. It cannot establish the physical DAC state. Distinguish this from [a healthy TX path that polls but never observes completion](../history/shutdown-v02.md).

## Regression results

Late Back replay (historical script, removed in v0.3.0) mounts distinct FAT chains containing identical CD FLAC samples, waits for the Files index to complete, polls PCM1 while playing and injects Back during a delayed sector read after 44,000 frames. The modeled SD delay is 2.1 ms. The USB acknowledgement and the TX service interval measure different events.

| ELF and Files count | Reserve before Back | TX gap across Back | Misses | USB acknowledgement |
| --- | ---: | ---: | ---: | ---: |
| Installed `3806d623…`, 32 | 4,967 frames | 2,020.1 µs | 1 | 4.164 ms |
| Patched `fe5e339a…`, 32 | 4,968 frames | 96.5 µs | 0 | 2.222 ms |
| Patched `fe5e339a…`, 1 | 4,968 frames | 94.8 µs | 0 | 2.251 ms |

A separate trace on the installed ELF observed a catalog rebuild during active TX with both one and 28 files. The overall service gap rose from 160 µs to 1,589 µs. Only the larger case missed a deadline. Both patched cases had an overall maximum gap of 160.5 µs, exact PCM before the fade, no further sector commands, successful modeled shutdown and the original Files selection restored.

The timing model records a miss but continues with at least one stereo pair in the FIFO. The separate recovery probe above tests the consequence of a persistent fault. The physical log cannot identify the exact first missed poll. Retesting on the Nano remains open.

**Historical replay, removed in v0.3.0.** The retired Python/Unicorn replay ran the single-file control and full-index test against the unstripped player ELF; the player build and install preflight included the 32-entry case.

The patched simulator image is `menu152-player-7c179d6df07880f0.bin`. It occupies 40 more bytes before the proof page and leaves 316 bytes free. The [second test build](../history/player-v02.md#second-build) is the comparison baseline.

## Physical Files retest on HW 1.0.0

On December 19, the installer verified the previous primary `c9a21334…` and both stock backups. It installed the deferred-restore build after the offline checks above. Full primary readback matched `2e83bdeae948a14610d7b6bc002ba087c385a43981da4291b6048d801169289b`. The secondary still matched stock `20e597ab…`. The Nano returned to Live on its original port after two Loader resets with Player Home checksum `584c2f94`, DAC ID `431310`, flags 2 and the expected high-page and scratch proofs.

The host probe (historical script, removed in v0.3.0) waited for the Files index, matched the saved bitmap and sent Play once. IDX1 showed 32 tracks, three folders, a full index, zero skipped items and an incomplete whole-card scan. The same 11,149,440-frame FLAC reached 121,101 frames (2.52 seconds of PCM) before stopping at the three-second host deadline. Back restored the same selected file. Media, codec and PCM error fields were all zero, the recovery bytes were zero and audio remained available (flags 2). An independent read one second later confirmed those fields and the selected file. The previous failure in this view reported 35 and 163 and locked playback.

**The digital Stop check passed. The stricter shutdown check remains open.** The probe exited 1 because timed shutdown was set. The firmware accepted the verified timed fallback without observing fresh power-down completion. No repeat Play was sent. This test provides no analog output or restart qualification.

The minimum hardware FIFO level was 13 words. The software reserve minimum fell from 4,374 frames near startup to 17 frames (0.35 ms) before Stop. Maximum measured FLAC frame time was 90,505 µs, sector read 3,110 µs and refill 5,742 µs. Sustained playback remains unverified. Local evidence is in `target/deploy/slots-7hjpqv_u/` under `health.json`, `flac-test.log` and `after-test.txt`.

## FLAC reserve follow-up

The next build removes the staging copy for decoded FLAC samples. It writes at most 128 bytes (32 stereo frames) at a time into the same ring used for compressed tracks. A short output at the ring boundary resumes on the next refill. The steady-state comparison used the CD fixture and a 2,700 µs modeled sector delay, a stress scenario independent of the physical card.

| Output path | File polls per visit | Minimum reserve in stereo frames | Maximum refill | Maximum TX service gap |
| --- | ---: | ---: | ---: | ---: |
| 64-byte staged baseline | 2 | 2,471 | 5.799 ms | 160.5 µs |
| 128-byte staged | 4 | 3,404 | 7.272 ms | 160.9 µs |
| 128-byte direct | 4 | 3,700 | 7.284 ms | 160.7 µs |
| 128-byte direct, selected | 2 | 3,649 | 5.450 ms | 160.6 µs |

All four matched 62,416 reference frames and had zero modeled FIFO misses. Keeping the two-poll bound preserved most of the reserve gain while shortening the longest refill. The effect depends on the workload. At 1,100 µs the minimum reserve changed from 4,972 to 4,908 frames. The direct path adds 52 bytes, leaving 264 bytes below the proof page. Reproduce the stress case after building the player with the standard script.

**Historical replay, removed in v0.3.0.** The retired Python/Unicorn replay ran the stress case with `--profile menu152-player --cadence --cd --sd-us 2700` after building the player; current Rust linked tests are in [sim/tests/dual_core.rs](../../sim/tests/dual_core.rs) and [sim/tests/nano_endurance.rs](../../sim/tests/nano_endurance.rs).

## Physical direct output retest

The installer verified full primary `a5d5262a2209c97e2471430b2d01b6cae2a8ca80cc8654deb0ce1fa6bec37bf6` and stock secondary `20e597ab…`. After two Loader resets, Player Home, DAC identity, high page and scratch passed. The linked ELF is `044b84cc2ee3b15e48d3faa592eadf662bc9f9c548624d92465256df620320f9`. The native simulator RX payload and packed Nano RX both hash to `82af011771b31d2bbc6b25851e020634c94b07ce9d5505c0818668f231b279ee`.

On the same day, the same 32-entry Files view and exact FLAC bitmap passed the probe's selection check. One Play and a three-second host deadline yielded 124,713 stereo frames (2.60 s of PCM). The minimum active software reserve rose from 17 to 2,062 frames (43.0 ms) in these two short runs. The hardware FIFO minimum remained 13 words. Maximum refill took 5,867 µs, maximum FLAC frame time was 91,708 µs and the longest sector read took 3,109 µs. The running minimum continued to decline late in playback. These single runs cannot establish sustained throughput.

Back restored the same selection. Media, codec and PCM error fields were zero, flags remained 2 and recovery bytes were zero. A second read one second later agreed. Digital Stop passed. The strict probe exited 1 for the timed fallback again. The next lifecycle check requires [synchronized physical measurements](../history/shutdown-v02.md#hardware-evidence-still-needed). Local evidence is in `target/deploy/slots-pk6dpwf7/` under `health.json`, `flac-test.log` and `after-test.txt`.

## Sustained playback in Virtual Nano

The [full-track test](../../sim/tests/nano_sustained.rs) boots the same 152 KiB RX image verified above. It mounts a generated 16-bit, 44.1 kHz stereo FLAC on a virtual FAT32 card and navigates to the track using the firmware controls. The fixture matches the hardware test track's duration, 3 min 52.28 s. Its audio and compressed data differ from the file on the physical card.

Run from the repository root with the FLAC command-line encoder on PATH. The test uses no USB or host audio device.

```sh
NANO_RX=target/firmware/menu152-player-82af011771b31d2b.bin \
  cargo test --offline --locked --release -p echolab-sim \
  --test nano_sustained -- --ignored --nocapture
```

The reference uses the original PCM, linear interpolation, the default 15% gain with a 10 ms ramp and the captured high bits of each I²S slot. The first pass matched all 11,149,440 stereo frames at 48 kHz and returned to the selected row. Play through browser return took 80.57 seconds of wall time running the emulator unthrottled.

A second pass matched the same PCM and delivered 768 stereo frames per complete 16 ms tick during playback. After teardown the selected row remained visible with no further I²S output for five ticks. Virtual Nano models time using instruction counts. Physical SD latency, analog shutdown and desktop audio scheduling remain separate checks.

## Sustained hardware retest

A read-only Loader check matched the full primary and stock secondary above. After reset, Player Home passed with flags 2. With the jack empty, the saved Files FLAC was selected from the 32-track index. The probe used a 232 s deadline and a frame limit one second before EOF. Only one Play was sent. No Back was sent before the fault.

Playback stopped at 419,073 of 11,149,440 output frames (8.73 s). The minimum software reserve fell from 1,013 to 300 to zero in the last three samples. PCM 41 indicates an empty active software queue. Hardware FIFO minimum was 13 words. Peak FLAC frame time was 97,617 µs, peak sector read 3,108 µs and peak refill 5,936 µs. These maxima alone cannot isolate the cause of the deficit.

The settled report showed media 2, codec 0, PCM 41, timed shutdown 1 and flags 0. A later read confirmed lockout. Local readbacks, boot health and telemetry are under `target/deploy/slots-m44iqv1q/`. Compare the real track's sustained decode and SD service costs with queue consumption before another attempt.

## FLAC throughput changes

The first revision batched PCM queue updates, increased output slices to 64 frames and decoded runs of short Rice codes with up to eight prediction coefficients. On the same physical track it reached 445,823 frames (9.29 s) before PCM 41, timed shutdown and lockout. Peak sector time remained 3,108 µs, and the peak FLAC interval reached 104,330 µs. See `target/deploy/slots-bdj2wtsk/sustained.log`.

The next revision uses the [12 MHz transfer setting](sd.md), extends the fast predictor to 12 coefficients and keeps the shorter service interval for 64-bit prediction. The embedded build optimizes MP3 setup for size while retaining the kernel optimization level. The 152 KiB image has 840 bytes below the high page. Primary SHA-256 is `b805c63751433f417127f9157f2afb4fc885c37cba8e82ab7d2d367b874ed30d`, with RX `5ce9d23b7d119fb0c253a9d82a0d08e1503e176a741a5db5247c1a51058a4bfd`.

With 3,200 µs of injected CMD17 delay the original build hit PCM 41 after 53,498 frames. The revised build matched all 62,416 frames with 3,529 frames minimum reserve and no modeled FIFO misses. This synthetic replay is included in the player build. The delay is an input to the replay. It does not measure the card or model the physical wire speed. The Stop replay now allows up to three PCM1 snapshots for the outer loop to publish the transmitted frame count. It checks faults and queue state on each read.

## Sustained SD playback result

On HW 1.0.0 the installer verified both slots and the startup checks. With the jack empty and a full 32-track index, the same FLAC played 11,106,020 of 11,149,440 frames (231.38 s). The probe requested Back at the first poll within one second of EOF to avoid automatic advance. All 1,162 active snapshots advanced. The minimum reserve was 4,494 stereo frames (93.63 ms), with 10 words minimum in the hardware FIFO. Peak FLAC interval was 73.130 ms, peak sector time 2.415 ms and maximum refill 7.548 ms. The transfer clock and decoder both changed, so this run cannot isolate their contributions.

Back restored the exact browser selection. Media, codec and PCM errors stayed zero, with flags 2 and clear recovery bytes on the later read. The strict test exited 1 because shutdown used the timed fallback. The DAC did not confirm completion. No analog listening, restart or physical EOF test was performed. See `target/deploy/slots-0amvmupa/` for the readbacks, health report, progress and sustained log. Virtual Nano independently matched all 11,149,440 frames of the synthetic fixture through EOF using this RX image.

## Lockout after multiple tracks

A later Live session on the 12 MHz player showed flags 0, DAC ID 431310, 285 inputs and a recovery record of `01010000000000001a0000`. Recovery result 1 means the emergency path could not establish the mask and clean status baseline needed to arm its completion check. It took zero completion samples and reported receiver cleanup code 26. This is distinct from normal timed teardown. The first fault code was unavailable. PCM1 showed zero output counters with 8,170 frames queued. Reset without flashing restored Player Home with flags 2. The local capture is in `target/deploy/slots-0amvmupa/user-fault.txt`.

The old player permitted a new track prefill during lockout before the audio readiness check prevented playback. The linked WAV regression injected a shutdown fault and reproduced loss of the original PCM1 fields on retry. The revised player checks readiness before resetting statistics or opening the new track. Two subsequent Play requests retained the fault and recovery fields in the offline replay. The injected fault tests retention only. It does not identify the initiating physical failure.

## Artists lockout on the diagnostic build

The installed fault-retention player on HW 1.0.0 has primary SHA-256 `26e7269d55289eb88b27dc97d4bdb381a6d9a9e4113d53f124dd76c7b3779414` and RX `fe9279804d89ccbcd1de250194fc1bfa53f4754369895392ffa7e0550cc3fed8`. Both slots verified. Bench evidence is in `target/deploy/slots-2qu2efw6/`. Two mirror page reads timed out in the first two sessions while playback continued. Rapid Next/Previous and selecting across all 32 Files entries did not reproduce the audio lockout.

The next test began on a selected Files row. Press Play, let audio advance, press Select to browse, Back to the Files tile, rotate one step to Artists, then Select. The test checked the Artists tile before that last input. Immediately before Select, PCM1 reported 107,906 frames. The next report showed 108,526 frames, media 0, PCM 35, codec 163, shutdown 0 and flags 0. A later read agreed. No further input was sent. See the `browse5` capture directory (`log`, selection helper and `settled.bin`).

The hardware FIFO was empty or had flagged an underrun. The software reserve still held 7,387 stereo frames and its minimum was 5,170. Codec 163 combines 35 with cleanup unconfirmed (128). Recovery `01010000000000001a0000` matches the earlier field report. This differs from PCM 41 and from a clean timed Stop. Opening Artists synchronously calls `index.open` and `rebuild` in the input path. Measure the TX service gap across that operation with a full index before attributing the entire gap to sorting.

## Servicing audio during catalog navigation

The 32-entry catalog fits in memory, but rebuilding a sorted view can take 496 comparisons. The player now pumps the transmit FIFO before processing each slot and before each comparison during Open, Enter and Up. Duplicate labels with the same interned offset compare equal immediately. The existing queue, sort order and shutdown handling remain in place.

The linked Virtual Nano test `browse_full_catalog_during_playback` uses 32 distinct WAV artist tags in ascending order. It starts playback in Files, opens Artists, checks the first and last artist, then visits Albums and returns to Files. It checks the stereo waveform in every million-instruction interval throughout navigation. Run it with the [endurance tests](../history/shutdown-v02.md#player-endurance).

A temporary counter accumulated the emulator's 64-instruction ticks between TX FIFO level reads while transmission was enabled. During Artists selection the diagnostic ELF reached 64,448 simulated instructions and lost audio. The revised ELF peaked at 3,520 during that action and 7,168 across the entire browsing sequence. The virtual FIFO holds 16 stereo frames at 500 instructions per frame. These are emulator timings, with up to one tick of quantization error. The [hardware retest](../history/large-card.md#hardware-retest) passed on the original card with the subsequent paged player build.

The revised 152 KiB image leaves 208 bytes before the high page. RX SHA-256 is `eb53af21833cf0ea8707723744db888f1e428a49ab325fb95debe89061ea415a`, primary SHA-256 `21d0fa0d39b870a1d71434a696701b00a1248d9da160642d76edab6f27848b38`.
