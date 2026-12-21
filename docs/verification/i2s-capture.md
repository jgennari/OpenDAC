# Offline I²S wire capture check

Use a single independently timed digital capture from the isolated [TXL2](../history/dma-linked-bench.md) or [TXR2](../history/dma-rolling-bench.md) bench. The normal monitor keeps the I²S1 pad routes disconnected. Follow the bench's isolation procedure to obtain an observable wire signal. Establish probe points, channel mapping, thresholds and allowable loading on the fixture. The checker requires only the exported signal levels and timestamps.

## Export and run

Capture from before the first clock through the last right-channel LSB. Export a CSV where the first record after the header gives initial levels and each subsequent record gives the levels of all three signals after any changes at that time. Keep every transition, including falling BCLK edges. Repeated snapshots with unchanged levels are allowed.

```csv
time_s,bclk,lrck,data
-0.000001000,0,1,0
0.000000000,0,0,0
0.000000081,1,0,0
```

Rename analyzer columns to the four names above and convert timestamps to seconds. Use strictly increasing timestamps and digital levels `0` or `1`. Coalesce changes recorded at the same timestamp into one snapshot. Keep enough timestamp resolution to distinguish each edge, including LRCK and DATA changes from BCLK's sampling edge. The file should contain one burst and can include clock-idle snapshots before and after it.

```sh
xtask='cargo run --offline --locked --quiet -p echolab-xtask --'
$xtask check-i2s-capture edges.csv --rate 88200
$xtask check-i2s-capture edges.csv --rate 96000
```

The bench commands share an identical payload. For each block of 480, 401 and 463 frames, left is `(block << 20) | (position << 8)` with one-based block and position. Right sets bit 31 of left. All 480 following stereo frames must be zero. This follows the shared marker producer (historical source: `../../board/src/bin/menu/handoff/dma_trial/linked.rs`) and the [I²S1 configuration](../../board/src/codec/native.rs). Normal I²S uses rising-edge sampling, 32 bits per slot, MSB first, low LRCK for left and a one-BCLK MSB delay. The LSB is sampled at the next channel boundary. With LRCK already low in the initial snapshot, the first observed right boundary can establish the first left word if all 32 bits are captured.

The nominal BCLK/LRCK pairs are 5.6448 MHz/88.2 kHz and 6.144 MHz/96 kHz. The checker measures BCLK from rising edges and LRCK from successive raw transitions. Defaults allow 1% mean rate error and 20% error per BCLK period and LRCK half-period. Record any changes made with `--rate-tolerance-pct` and `--period-tolerance-pct` with the result. Exact left/right comparisons catch repeated, missing or reordered marker frames. Timing identifies missing or stretched clock cycles even when the wire data is zero.

## Compare independently supplied PCM

Provide raw interleaved L/R little-endian 32-bit **wire words** and the exact number of appended zero frames. Convert or pack source samples into the expected transmitter words beforehand. The checker compares all 32 bits and performs no WAV parsing or sample scaling.

```sh
xtask='cargo run --offline --locked --quiet -p echolab-xtask --'
$xtask check-i2s-capture edges.csv --rate 96000 \
  --pcm expected.le32 --silent-frames 480
```

Pass requires the complete expected sequence and exact complete frame count. A failure reports the first failing check and exits nonzero. A pass prints measured rates and counts the trailing BCLK samples beyond the final LSB. An incomplete edge fragment can remain at either capture boundary. Extra complete frames, including extra clocked silence, fail the bench check. An acquisition that ends before the last LSB also fails. Identical zero words establish silence and its clocked duration. They cannot identify which DMA descriptor supplied it. A clipped capture can hide activity outside the recorded interval, so retain the full burst and idle context.

The checker qualifies the exported digital samples. Descriptor writeback, FIFO and IRQ state, analog signal integrity, and fixture isolation require their own evidence. Its tests use synthesized analyzer snapshots, including nanosecond timestamp quantization.

```sh
cargo test --offline --locked -p echolab-xtask check_i2s
```
