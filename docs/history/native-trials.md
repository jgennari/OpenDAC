# Native-rate Nano trials

On the USB-powered HW 1.0.0 Nano, the f11 full build played both stereo 24-bit FLAC originals through EOF at the intended cadence. Both directions of rate switching passed. The headphone jack was empty. These results cover firmware timing and completion, not analog fidelity.

## USB Loader monitor

- **CAL handshake** (`target/launch/cal-live.json`). With the inherited 48 MHz clock and an eligible handoff, Core B published the `CALB` marker. The probe reported `ready` and `restored`, with all three guard checks set. CAL reset was reasserted, the clock gate readback matched, and the before and after CAL and DMA snapshots matched. [Core B probe](../verification/core-qualification.md) · [Loader handoff](../firmware/cal-handoff.md#usb-loader-result-on-hw-100)
- **DMA TX** (`target/launch/dma-live.json`). At each programmed rate, DMAC1 completed a 480-frame zero block and a 480-frame zero drain block with I²S1 pads disconnected and the inherited 48 MHz parent. Both reports returned `complete` and `restored`, with zero DMA error and TX status, empty final FIFO, and the channel disabled. The monitor observed 522,942 cycles at 88.2 kHz (expected 522,448) and 480,868 at 96 kHz (expected 480,000). These counts are relative to the inherited clock. [DMA trial procedure and limits](dma-trial.md)

These trials cover a marker publication and finite silent TX. Battery cold boot, runtime Core B retirement and SRAM ownership under load, visibility of arbitrary DMA sample data, and boosted clock transitions remain open. The disconnected pads leave LRCK, BCLK, and sample alignment unmeasured.

## Integrated player

The local originals are `target/hires/96000.flac` (16,416,000 stereo frames) and `target/hires/88200.flac` (14,985,173 frames). The player trials below ran on HW 1.0.0. The digital-only checks used a muted output. Full-track tests with analog output enabled used an empty headphone jack.

| Build | Result | Local evidence under `target/launch/` |
| --- | --- | --- |
| First integrated run | 96 kHz starved after 4,320 completed frames and quarantined on DMA abort error 11. | `anchor1.log` |
| f3 (`62f9646`) | Both rates starved at 9,120 completed frames with fault 23, one underflow and cleanup error 0. | `f3anchor.log`, `f3cold.log` |
| d4 | Both rates repeated the 9,120-frame failure. The meter reported about 20.0k and 21.2k accepted frames/s at 96 and 88.2 kHz respectively, with about 84 ms of observed PCM mailbox emptiness. | `d4anchor.log`, `d4cold.log` |
| d5 | The 96 kHz time series ended at the same fault. Paired live CAL and Core A deltas imply about 191 MHz, with 93.6% of the sampled CAL elapsed delta spent on worker work and 3.6% waiting for input. | `d5series.log` |
| d6 | The first localized build refused the retained mirror contents at 96 kHz (fault 8, startup detail 16, zero DMA submissions). Its admission required a zero or exact-current mirror. | `d6anchor.log` |
| d7 | After admitting stable retained SRAM and staging CAL code locally, the 96 kHz run completed 1,017,120 frames (10.6 s of source audio). Back returned to the library in phase 4 with zero fault, underflows and cleanup error. | `d7anchor.log` |
| d8 diagnostic | The full 96 kHz track finished in phase 4 with all 16,416,000 frames, zero fault, underflows and cleanup error, and a timed shutdown. The cold 88.2 kHz selection failed muted startup with fault 25 and zero source PCM. | `d8whole.log`, `d8cold.log` |
| f9 full | The full 96 kHz track finished in phase 4 with all 16,416,000 frames, zero fault, underflows and cleanup error, and a timed shutdown. The cold 88.2 kHz selection failed muted startup with fault 25 and zero source PCM. | `f9whole.log`, `f9cold.log` |
| d10 diagnostic, sweep enabled | The 88.2 kHz run completed 293,760 frames (3.33 s of source audio) before Back, finishing in phase 4 with zero fault, underflows and cleanup error. | `d10sweep.log` |
| d10 diagnostic, sweep disabled | The next selection at 96 kHz quarantined in phase 6 with zero source PCM, fault 24 and DMA abort timeout 11. | `d10nosweep.log` |
| f11 full, muted | After boot, 88.2 → 96 → 88.2 kHz played 496,320, 472,800 and 435,840 frames before Back. Each passed the silent cadence check and ended in phase 4 with no fault, underflow or cleanup error. | `f11cold.log`, `f11switch.log` |
| f11 full, analog enabled | 88.2 kHz completed 14,985,173 frames, then 96 kHz completed 16,416,000. Both advanced automatically. Back stopped the next track. Returning to 88.2 kHz and stopping again succeeded. All three native runs recorded phase 4, zero faults, underflows and cleanup errors, and timed shutdown. | `f11whole.log`, `f11anchor.log`, `f11return.log` |

The verified f11 candidate SHA-256 was `2d841b32eaa9a928930b1ba6300673b9fb7c6d3f8db550e0ad0b3ff52981dc40`. The full build recipe reproduced the flashed bytes. Timed shutdown records the fallback path, without a hardware power-down acknowledgement.

The d7 DMA frame counter advanced at roughly 96,000 frames/s with 88,200 Hz selected, including on an 88.2 kHz repeat (`d7cold.log`, `d7cold2.log`). The d8 and f9 cadence guard measured 20,016 µs and 4,975 µs respectively over 1,920 silent frames at 88.2 kHz. Those intervals imply about 95.9 and 385.9 kframes/s against the expected 21,769 µs at 88.2 kHz. [Playback clocks](../firmware/playback-clocks.md)

D10's sweep used zero samples, disconnected pads and disabled DMA while testing I²S FIFO cadence. The nominal 88.2 kHz settings measured about 114 µs per ten frames in all three phases. The d8-style boosted /4 route measured 454 µs in phases 1 and 2. During subsequent 88.2 kHz playback, the host samples from 0.40 to 3.51 s show 274,080 more completed frames, about 88.1 kframes/s. The disabled-sweep run used a different rate and followed the swept run. The pair leaves the effect of the sweep on startup unresolved. Absolute LRCK and BCLK, sample alignment, battery cold boot and analog output still require measurement. [Clock sweep and status interface](../firmware/native-player-build.md#historical-d10-clock-sweep)

F11 feeds the divider at 48 MHz for both rates (192 MHz / 4 during playback). It stages an equivalent doubled ratio on bypass and writes 147/625 or 32/125 after selecting the running fractional source. Register readback alone failed to distinguish a stale effective rate. Before unmuting, the player checks 1,920 silent frames against 21,769 or 20,000 µs with a 500 µs tolerance. This checks the DMA cadence. LRCK, jitter and the analog signal still need external measurement.

The offline d6 replay matched 18,432 stereo frames at 96 kHz against libFLAC, with observed CAL instruction fetches in the mirror. The d7 startup replay exercised refusal on changing mirror contents and launch with stable retained SRAM through a modeled DMA-busy cleanup. [Build and memory checks](../firmware/native-player-build.md)

## Base-rate PCM24 regression

On f11, the 44.1 kHz stereo PCM24 file with 7,525,720 samples per channel still took the foreground conversion path to 48 kHz PCM16. The original report stopped at 85,263 output frames. A fresh USB boot reproduced the failure at 105,325 frames without a preceding native session. PCM1 reported media 2, software queue error 41, codec 0 and timed shutdown. The worst observed times to produce a decoded block were 119,310 and 117,283 µs. Each 4,608-sample block represents 104,490 µs of music. These measurements include storage and foreground scheduling. They cannot isolate SD latency or decoder execution time. See local logs `target/launch/gracie-fault.log` and `target/launch/taylor1.log`.

F15 routes supported 24-bit stereo files to Core B at 44.1, 48, 88.2 and 96 kHz. Clock setup and route validation share the same CKR selection. The 16-bit FLAC path still produces 48 kHz PCM16. On the experimental image, **all four native rates boot muted** until explicitly enabled for a monitored analog test.

On the USB-powered Nano, f15 completed the entire 44.1 kHz file with analog output enabled and the headphone jack empty. It delivered 7,525,720 of 7,525,720 frames, recorded zero underflows, faults and cleanup errors, used timed shutdown and advanced to MP3. The next 16-bit 44.1 kHz selection played for 16 seconds before Back with 4,439 frames of minimum reserve. A separate 24-bit 48 kHz recording passed muted startup and an analog-enabled run through 445,920 frames before Back. See `f15whole.log`, `f15gracie.log` and `f15hoz48.log` under `target/launch/`. The 152 KiB full build had 580 bytes of RX margin. Its verified candidate SHA-256 was `428fcb2c22bbd8678eddc91d8f583495937aa8ce1abe904bd99b2f473e799c1b`.

The optional local regression uses the 31,966,941-byte file at `target/fault/taylor.flac`. With FFmpeg installed, the following test compares the full recording at the modeled DMA boundary. The original file is outside version control.

```sh
cargo test --locked -p echolab-board --release --features live-player --test native_pipeline taylor_matches_independent_pcm_at_dma_boundary -- --ignored
```

## Historical offline replay

**Removed in v0.3.0.** The retired Python/Unicorn scenarios replayed `target/launch/d7/menu.elf` against occupied-core and DMA-busy conditions. The results below are retained as evidence.

## Buffering and source replay

The [full 152 KiB build](../firmware/native-player-build.md) retains MP3, USB DAC and USB File. The native player uses 2,048 bytes of compressed read-ahead and a 7,134-frame stereo PCM reserve (74.3 ms at 96 kHz). It waits for prefill before starting the music. Once the output is isolated, the DMA controller gives an in-flight silent block time to finish before attempting suspension. Any failed retirement still blocks resource reuse. The status detail identifies the last failed retirement check.

The [source replay](../../board/tests/native_source_replay.rs) uses the CAL decoder and mailbox with one worker poll every 16 µs and fixed latency per sector. At 1,200 µs per sector, both full recordings had zero modeled frame deficit with read-ahead. The 96 kHz recording had a 448,982-frame deficit without it. The decoded frame counts and PCM hashes agreed in both cases. At 1,600 µs per sector the model with read-ahead fell behind on both recordings. This comparison isolates scheduling effects under the model’s fixed delays.

With the two local recordings available, run the comparison from the repository root.

```sh
cargo test --locked -p echolab-board --features live-player --release --test native_source_replay -- --ignored --nocapture
```

## MP3 regression on the full experimental build

The compact build ran out of buffered PCM on the 192 kbps CRC fixture. The full native variant now batches up to twelve decoder input steps, checks for USB control work between reads, doubles the PCM publication slice from 192 to 384 and optimizes the synthesis kernel for speed. The linked ARM replay at a modeled 1,100 µs CMD17 delay produced all 144,000 frames at both 128 and 192 kbps. The FIFO checksums were `56028559` and `90406d5f` respectively. The f9 linked replay reported zero missed deadlines and a three-word FIFO minimum at 192 kbps (`target/launch/f9mp3.log`). The f9 full image left 628 bytes before the high proof page. F11 reproduced both checksums with zero missed deadlines and a two-word FIFO minimum at 192 kbps (`target/launch/f11mp3.log`).
