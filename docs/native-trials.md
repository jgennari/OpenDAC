# Native-rate Nano trials

Native 88.2 and 96 kHz FLAC playback is experimental. The HW 1.0.0 monitor passed the bounded CAL and DMA trials below. The separate integrated player run failed in digital-only mode.

## USB Loader monitor

- **CAL handshake** (`target/launch/cal-live.json`). With the inherited 48 MHz clock and an eligible handoff, Core B published the `CALB` marker. The probe reported `ready` and `restored`, with all three guard checks set. CAL reset was reasserted, the clock gate readback matched, and the before and after CAL and DMA snapshots matched. [Core B probe](core-qualification.md) · [Loader handoff](cal-handoff.md#usb-loader-result-on-hw-100)
- **DMA TX** (`target/launch/dma-live.json`). At each programmed rate, DMAC1 completed a 480-frame zero block and a 480-frame zero drain block with I²S1 pads disconnected and the inherited 48 MHz parent. Both reports returned `complete` and `restored`, with zero DMA error and TX status, empty final FIFO, and the channel disabled. The monitor observed 522,942 cycles at 88.2 kHz (expected 522,448) and 480,868 at 96 kHz (expected 480,000). These counts are relative to the inherited clock. [DMA trial procedure and limits](dma-trial.md)

These trials cover a marker publication and finite silent TX. Battery cold boot, runtime Core B retirement and SRAM ownership under load, visibility of arbitrary DMA sample data, and boosted clock transitions remain open. The disconnected pads leave LRCK, BCLK, and sample alignment unmeasured.

## Integrated player

In `target/launch/anchor1.log`, the experimental player opened the 96 kHz recording with digital-only mode enabled. Live status reported 4,320 completed source frames out of 16,416,000, one underflow (fault 23), and a maximum observed service gap of 13,359 µs. The player entered quarantine (state 6) with DMA abort error 11, leaving teardown unconfirmed. Live diagnostics remained readable.

The local originals in `target/hires/88200.flac` and `target/hires/96000.flac` are stereo 24-bit FLAC. Sustained playback of both originals under SD and UI load remains unqualified, along with stop and recovery, on-wire sample capture, and analog output. [Native session](native-session.md) · [Modeled playback](native-pipeline.md) · [Playback clocks](playback-clocks.md)

## Offline replay

```sh
python3 -B scripts/cal_probe.py --replay target/launch/cal-live.json
python3 -B scripts/dma_trial.py --replay target/launch/dma-live.json
```

## Revised player awaiting hardware retest

The [full 152 KiB build](native-player-build.md) retains MP3, USB DAC and USB File. The revised player uses 2,048 bytes of compressed read-ahead and a 7,134-frame stereo PCM reserve (74.3 ms at 96 kHz). It waits for prefill before starting the music. Once the output is isolated, the DMA controller gives an in-flight silent block time to finish before attempting suspension. Any failed retirement still blocks resource reuse. The new status detail identifies the last failed retirement check.

The [source replay](../board/tests/native_source_replay.rs) uses the CAL decoder and mailbox with one worker poll every 16 µs and fixed latency per sector. At 1,200 µs per sector, both full recordings had zero modeled frame deficit with read-ahead. The 96 kHz recording had a 448,982-frame deficit without it. The decoded frame counts and PCM hashes agreed in both cases. At 1,600 µs per sector even the revised model fell behind on both recordings. This comparison isolates scheduling effects. It does not measure the card, USB traffic, physical clock rates or analog output.

With the two local recordings available, run the comparison from the repository root.

```sh
cargo test --locked -p echolab-board --features live-player --release --test native_source_replay -- --ignored --nocapture
```

## MP3 regression on the full experimental build

The compact build ran out of buffered PCM on the 192 kbps CRC fixture. The full native variant now batches up to twelve decoder input steps, checks for USB control work between reads, doubles the PCM publication slice from 192 to 384 and optimizes the synthesis kernel for speed. The linked ARM replay at a modeled 1,100 µs CMD17 delay produced all 144,000 frames at both 128 and 192 kbps. The FIFO checksums were `56028559` and `90406d5f` respectively. Both completed without a missed deadline, but the 192 kbps run reached just two FIFO words. This is a regression check, not a supported maximum bitrate. The full image left 688 bytes before the high proof page.
