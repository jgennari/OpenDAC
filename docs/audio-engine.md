# Experimental audio engine for Nano HW 1.0.0

The offline `audio-engine` build routes SD playback through one PCM renderer. It is selected with `scripts/native-player.sh build --engine` using a dedicated `CARGO_TARGET_DIR`. Follow the [native build recipe](native-player-build.md) and [v0.2.0 roadmap](../ROADMAP.md#v020-audio-engine-epic) for experiment packaging and hardware qualification. The v0.2.0 GitHub release covers Virtual Nano assets. Physical flash promotion remains gated. [Release scope](releases.md)

| Source | Decode and output |
| --- | --- |
| Stereo FLAC16 and FLAC24 | Core B, at 44.1, 48, 88.2 or 96 kHz according to STREAMINFO. |
| MPEG Layer III at 44.1 or 48 kHz | Core B, at the admitted frame rate. |
| MPEG Layer III at 8, 11.025, 12, 16, 22.05, 24 or 32 kHz | Core B, with the existing conversion to 48 kHz. |
| Stereo PCM16 WAV at 48 kHz | Core A reads the validated WAV data range. CAL stays parked. |
| USB DAC | Existing 48 kHz PCM16 USB playback path and buffering. |

MPEG admission reads a bounded first-frame prefix at the offset calculated from the initial file prefix. It publishes the Xing, Info or VBRI frame count after gapless trim, converted to the output rate. Files without a usable count use a CBR estimate from the first frame bitrate and audio byte length. NTV1 and Now Playing use output frames for progress and duration. Core B checks the decoded rate independently.

FLAC and MP3 share one Core B workspace and mailbox. WAV uses 512 bytes of the compressed read-ahead arena and offers up to 32 frames at a time to the same PCM ring. WAV reads stop at the validated data-range boundary. The adapter keeps partial frames and retries a whole offer on backpressure. The renderer accepts signed left-justified stereo i32, with PCM16 in bits 31:16 and PCM24 in bits 31:8. It owns gain, slot packing, silence and terminal padding. Reported content frames exclude silence and padding.

Core A owns admission, SD input, mute, clocks and DMA. Core B owns compressed decode until verified retirement. The native session keeps its reservations through mute, DMA halt, SD retirement, CAL retirement where applicable, and clock restore. A teardown that cannot be verified quarantines the affected reservations. WAV skips CAL mirror preparation and launch. The menu can browse with sufficient PCM reserve or while paused. It lets an outstanding source read finish before browsing SD and retires an abandoned directory read before resuming source reads. The Core A reserve and USB workspace overlap by design and require exclusive ownership. The regular release and recovery build entry points continue to select their existing profiles.

## Offline evidence

The verified packages use a 155,648-byte RX window. Both current profiles passed the linked-memory audit, both saved Loader replays and candidate-to-ELF identity verification. The Loader replays stop at the application entry. The 7,134-frame source reserve covers producer delays. The TX FIFO holds at most 16 stereo frames, about 167 µs at nominal 96 kHz, and covers the serializer's immediate demand. Budget descriptors and payloads against the linked reservations before increasing the transport pool. [Build and check recipes](native-player-build.md) · [Memory budget](player-budget.md)

| Snapshot | Low RX margin before proof page |
| --- | ---: |
| Pinned f15 at `5db519e`, experimental `live-native-full` | 580 bytes |
| Increment legacy `--full` comparison | 500 bytes |
| Increment `--engine` with ARM read-only position-independent OpenCore code (ROPI) | 6,028 bytes |

The 6,204- and 6,200-byte figures came from earlier engine snapshots before ARM ROPI. The 6,028-byte package is identified by ELF SHA-256 `9102b6f9f936fd0aeaf77cb3e496afa2f749c72c8f2a9a010659d6631b83fcd7`. The ROPI change addresses absolute executable references that left the CAL mirror on the earlier build. The legacy build retains its OpenCore compiler flags. Host tests and Clippy passed for the default workspace and the board's `live-player`, `live-dma-trial` and `audio-engine` feature sets. Cortex-M3 release checks passed for the experimental profiles. [Pinned f15 evidence](audio-baseline.md) · [Build profiles](native-player-build.md)

- **Source fidelity.** The isolated FLAC16 increment matched all 7,262,976 frames of the 44.1 kHz Gracie reference against FFmpeg through the modeled DMA boundary. The MP3 adapter tests cover all nine encoded rates with FFmpeg fixtures, native and converted output, and comparison with the existing decoder. Earlier synthetic linked CAL mailbox replay covered native 44.1/48 kHz, conversion and Stop in a pre-staged worker context. WAV adapter tests cover partial reads and backpressure. [FLAC model](native-pipeline.md) · [MP3 adapter tests](../board/tests/core_mp3.rs) · [WAV adapter tests](../board/tests/wav_to_pcm.rs)
- **Linked menu.** Seven modeled Play and teardown cases passed on the exact ROPI ELF. FLAC16 at 44.1 kHz passed incompatible handoff refusal and late DMA Busy retirement. FLAC24 at 96 kHz passed changing mirror refusal, late DMA Busy retirement and gate-restore quarantine. WAV at 48 kHz and MP3 at 44.1 kHz passed late DMA Busy and teardown, with zero and one CAL launches respectively. These scenarios stop before source PCM. The 96 kHz/24-bit fixture is synthetic because “Here” exceeds the model's FAT fixture limit. [Linked menu verification](engine-verification.md)
- **Strict CAL MP3 replay.** The exact ROPI ELF decoded the 44.1 kHz pulse fixture through mailbox EOF from both a synthetic CAL context and the CAL snapshot captured at real menu Play. Both produced 27,342 frames and PCM16 checksum `31df4c74`. A CRC-protected fixture decoded PCM and acknowledged Stop. The replays kept every instruction fetch inside the CAL mirror and used 944 of 8,192 stack bytes. The same guard rejected the earlier ELF when `getbits_crc` fetched from original low RX. End-to-end menu playback remains open. The full playback model reached CAL launch and then stopped on the unmodeled native codec-bus check at `0x50010044`. [Strict CAL replay](../board/hello/live_cal_mp3_verify.py)
- **DMA.** The `--engine` profile uses foreground-serviced direct DMA with a rearm at every block. In the independent 96 kHz pacing model direct DMA underruns under either injected 600 µs pause despite queued source PCM. The finite linked implementation crosses both pauses with one arm, preserving the exact PCM sequence and silent tail. The separate TXL2 monitor's ELF replay checks 3,648 modeled words, terminal retirement and cleanup. [Paced transport model](audio-continuity.md) · [Finite TXL2 diagnostic](dma-linked-bench.md)

## IRQ engine and Here Back regression

`scripts/native-player.sh build --engine-irq` selects the opt-in `audio-engine-irq` profile. Digital-only 88.2/96 kHz FLAC uses immutable finite DMA lists with silent tails and CPU IRQ rearm between lists. Other native SD playback uses direct DMA. Continuous autonomous publication remains a separate qualification gate. The initial linked replay matched 23,040 “Here” frames despite 16 forced 600 µs foreground stalls, with zero modeled wire underruns. [Transport selection](../board/src/bin/menu/native.rs)

On hardware, the original `b87a87b` package faulted on Back from the 96 kHz “01. Here” FLAC after 524,160 credited frames, with zero reported playback underflows. NTV1 showed phase 6, fault 11, shutdown error 11 and render detail `0x0300` (DMAC FIFO halt gate). The exact linked baseline replay reproduced that signature with a nonempty suspended FIFO and 12,960 credited frames. The device capture leaves both a stuck suspend handshake and a completion race possible. See `target/v02/hereprobe.log` and `target/v02/stopverify-build/b87a87b-here-back.log`.

Run the linked regression from the repo root. The baseline command is expected to exit nonzero with the fault signature above.

```sh
target/board-venv/bin/python -B board/hello/live_engine_irq_verify.py \
  target/v02/merge-build/package-irq/menu152-player.elf --paced-sd --stop-fifo-low \
  --here target/here/here.flac --stop-frames 11520
```

The fix isolates the codec and disarms the IRQ, then keeps TX requests active for bounded natural retirement of the finite list, requiring its exact terminal witness. Forced cleanup requires acknowledged suspend, an empty DMA FIFO and channel disable. Failed cleanup quarantines the transport.

The fixed ELF at `target/v02/stopfix-build/package-irq/menu152-player.elf` (SHA-256 `46a17acd0c983356e01efe47c545ad78581739f5765bd5669624bdd4b8885bb4`) passed the same Here Back replay with 12,960 FFmpeg-matched frames. Linked 88.2/96 kHz EOF replays each matched all 8,193 frames. All three naturally retired an active list with `FIFO_EMPTY` low at disarm and finished at phase 4 with zero fault, underflow or shutdown error and clean SD, CAL, IRQ and route teardown. Pause, starvation and forced cleanup were covered by host tests. See `target/v02/stopfix.api` and `target/v02/stopverify.api`.

### Same-boot hardware results

The `3242705` Stop fix was installed on Nano HW 1.0.0 with exact primary readback, matching stock secondary readbacks and Live startup proof. See `target/v02/stopinstall.log` and `target/v02/promotion-install-engine-ksb5wkre.log`. The following runs used the same boot, NTC1 mode 1 and volume zero. Each completed in NTV1 phase 4 with zero reported faults, underflows and shutdown errors and reached Live idle.

| Track or workload | Result | Local logs under `target/v02/` |
| --- | --- | --- |
| “01. Here,” 96 kHz | Approximately 5 s and 45 s before Back. Two EOFs at 18,350,080 frames each. | `sfhere.log`, `sfsoak.log`, `navhere.log`, `navfullpair.log` |
| 88.2 kHz reference | Approximately 5 s and 45 s before Back. Two EOFs at 14,985,173 frames each. | `navref.log`, `navrefsoak.log`, `navreffull.log`, `navfullpair.log` |
| “07 - Anchor,” 96 kHz | Two EOFs at 16,416,000 frames each. | `anchor2.log` |
| “Here” controls | Pause then Back, pause/resume, Back at three varied timings, and Library browsing with advancing playback frames. | `navsuite.log`, `navbrowse.log` |
| “Malibu” → “Sigh No More” | Automatic 96→44.1 kHz transition. Last source poll at 23,315,040 of 23,322,880 frames, with exact EOF missed between polls. Successor advanced another 223,200 frames in the follow-up and stopped cleanly on Back. | `mixedhw.log`, `sighhw.log` |
| Short direct-DMA playback | “Sigh No More” (44.1 kHz FLAC16), “Fortnight” (44.1 kHz MP3), “The Fate of Ophelia” (48 kHz FLAC) and `ECHO01.WAV` (48 kHz PCM16) each advanced at least five seconds, then passed Back and idle. The run ended at Player Home. | `compathw2.log` |

The earlier `sfref.log` attempt stopped at an OLED snapshot timeout before Play. Live USB `SET_REPORT` status errors interrupted `sfsuite.log` and `sffullhere.log`, and both logs recorded clean Back cleanup. The `navfix` harness rechecked unchanged OLED snapshots, used bounded single-detent navigation and retried transient read-only status exchanges. The reference soak and EOF logs record successful recovery from those USB errors.

The mixed-rate harness aborted after auto-advance because it expected IRQ rearm telemetry on the 44.1 kHz successor. The follow-up used the direct-DMA expectation of zero IRQ timing, verified playback progress and completed Back. The first compatibility run (`compathw.log`) stopped before sending Back when OLED animation changed the guarded revision. The follow-up (`sighhw3.log`) picked up the still-playing track and stopped it cleanly. The corrected guard retries only the pre-send OLED check and sends each Back once.

These runs establish device-reported playback and teardown under Live. Independent wire timing, PCM continuity and analog output remain open.

## Experimental codec output over IRQ DMA

`scripts/native-player.sh build --engine-output-irq` selects the separate `audio-engine-output-irq` profile integrated at `05b07a8` and writes to `$CARGO_TARGET_DIR/package-output-irq`. Use a dedicated target directory. Every native profile boots in NTC1 mode 1 (digital-only). Set mode 2 through NTC1 at idle on the experimental profile and verify the reply reports mode 2 with status 0. Set mode 1 at idle to restore digital-only operation. Active playback, cleanup and quarantine refuse mode changes. The existing muted monitor requires mode 1.

| NTC1 mode | Codec output | Local SD transport |
| --- | --- | --- |
| 0 | Audible | Direct DMA |
| 1 | Digital-only | IRQ DMA for 88.2/96 kHz FLAC on IRQ profiles. Direct DMA for other admitted tracks. |
| 2 (experimental profile only) | Audible | IRQ DMA for 88.2/96 kHz FLAC. Direct DMA for other admitted tracks. |

Mode 2 starts with zero-filled DMA slots. The player checks the elapsed time across four 480-frame blocks within 500 µs of the expected duration and checks codec status and register readbacks before publishing ramped source PCM. Pause can finish the active bank and preserves published PCM for resume. Back and EOF wait for a retired silent tail. The codec then keeps TX on silence through the 150 ms mute-to-HP power-down guard and the 100 ms HP-to-ASP power-down guard. IRQ disarm precedes final DMA retirement.

On transport fault, the emergency codec mute is a best-effort write. Fault-silence feeding requires confirmed IRQ disarm and verified DMA quiescence. If shutdown cannot be verified, the player retains ownership in quarantine. The IRQ checks the first 32 bytes of each Core A stack as canaries. Foreground service checks for rearm progress over four 480-frame periods plus 2 ms. These checks sample memory and transport progress when service runs. The paced model observed a mute write within 20 ms for the injected unmute readback fault and stuck DMA case. That timing is model evidence. Physical qualification still requires independent LRCK, BCLK and stereo PCM capture to establish uninterrupted rearm, verify the LLP seed stays off the wire and measure fault response, plus electrical checks and a broader listening matrix.

The linked replay in `board/hello/live_engine_irq_verify.py` opts into mode 2 only with `--codec-irq`. The experimental package matched FFmpeg at both rates, exercised Back and EOF with a nonempty final silence DMA list at disarm, and completed a same-boot restart at 96 kHz. The unmute readback fault retired with zero source frames. The stuck DMA fault quarantined with ownership retained. See `target/v02/outputirq.api` for the exact ELF and replay commands.

### Bench install and listening

- **Install.** The `05b07a8` bench install on Nano HW 1.0.0 returned verified destination readback pins. [Install log](../target/v02/audioinstall.log)
- **Digital-only control check.** At volume zero, “01. Here” started at 96 kHz, paused at 38,880 credited frames and returned to Player Home after Back. NTV1 finished in phase 4 with zero reported faults, underflows or shutdown errors. Auto Advance was restored to On. [Control log](../target/v02/zeroaudio.log)
- **Listening check.** Separately, with NTC1 mode 2 confirmed on `05b07a8`, the owner selected “Here” on the physical Nano and reported “it sounds great!” This was a subjective observation. No electrical measurements were taken, and formal qualification remains open.

## Remaining qualification

1. **Prove finite TX on the Nano.** Confirm standalone Loader ownership of the guarded TXL2 arena, which overlaps the stock SRAM map. With the DAC and amplifier isolated, verify DMA visibility, descriptor writeback, terminal ordering, halt and quarantine. Verify underrun status is captured at terminal observation before cleanup clears it. Capture every stereo marker and the silent tail on an independent timebase at 88.2 and 96 kHz across unattended boundaries. TXL2's intact source markers and aggregate drain timing leave short wire errors undetected. [Finite chain physical gates](dma-chain.md#physical-gates) · [TXL2 procedure](dma-linked-bench.md)
2. **Qualify continuous publication before menu use.** Establish the prefetch bound and the latest safe link publication time, keep reachable descriptors and PCM immutable under the ownership protocol, and prove exact retirement before reuse. Exercise queue wrap, late publication, starvation, stale events, EOF silence and abort. An immutable finite batch ends at its silent tail. Reserve storage and clocks through uncertain halt. [Transport and session acceptance](../ROADMAP.md#ownership-and-acceptance)
3. **Finish source and menu regression checks.** Reproduce the reported navigation skipping. Test active SD removal, reinsertion and same-boot playback recovery. Extend active catalog and track-replacement checks under real SD latency. Complete the remaining linked and physical playback matrix, including sustained playback and EOF for MP3, FLAC16 and WAV, CAL stack high-water, worst-case MP3 frame time and cancellation latency. Capture an exact Malibu EOF witness when repeating the mixed-rate test. Qualify audible cold starts for all local formats before changing the experimental digital-only default. [Experimental playback modes](native-player-build.md#playback-and-qualification-modes)
4. **Qualify USB and physical playback.** Keep the separate USB DAC FIFO feeder until real 48 kHz host packet pacing, drift and bounded queue behavior are measured. HW 1.0.0 lacks a verified PCB map for LRCK, BCLK, SDOUT, MCLK and probe ground. Leave internal probes disconnected until revision-matched documentation or fully unpowered tracing verifies accessible points, reference ground and voltage domain. See `target/v02/wiring.api`. Then instrument sustained runs of “Here” and the 88.2/96 kHz references for LRCK, BCLK, PCM continuity and deadline headroom under SD, catalog and Live load. The reported “Here” crackle remains unattributed. Complete battery cold start, both Loader recovery paths and the unloaded two-channel checks for startup and Stop transients, residual DC and idle power. [USB modes](usb-modes.md) · [Digital and analog acceptance](../ROADMAP.md#ownership-and-acceptance)
5. **Keep physical flash promotion gated.** Review the experimental profile for physical distribution after the hardware and regression gates pass. Verify packaging, hashes, desktop/browser boot and import, and OpenDAC.io artifact identity for Virtual Nano releases. Retain the prior release and rollback. [Release checks](releases.md) · [Recovery](recovery.md)
