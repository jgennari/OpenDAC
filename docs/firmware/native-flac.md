# Native FLAC on Nano

## Decoder and transport contract

`echolab_board::flac::Decoder::new_native(info)` creates a `Decoder<true>`. The caller parses STREAMINFO, skips metadata with `advance_metadata`, feeds compressed data through `step` while `needs_frame()` is true, and uses `output_i2s32(&workspace, dst)` to drain validated audio. Use the returned frame count to publish the written prefix of `dst: &mut [[i32; 2]]`. A zero-length destination makes no progress. Continue until `finished()`. Keep the same decoder and its 37 KiB workspace together throughout the stream.

Each output frame is one left word followed by one right word at `info.rate`. The signed sample occupies bits 31–8 for 24-bit files and bits 31–16 for 16-bit files. Low bits are zero. For example, 24-bit sample −1 becomes word `0xffffff00` and +1 becomes `0x00000100`. These are I²S slot values. When serializing them to a byte buffer for Nano DMA, use little-endian 32-bit words. No gain or resampling is applied. `info.bits_per_sample()` gives the source depth and `info.source_frames()` gives the native stereo frame count when declared. The parser supports stereo 16- and 24-bit FLAC at 44.1, 48, 88.2 and 96 kHz with blocks up to 4,608 frames.

The shipping player uses `Decoder::new(info)` and `output()` for its 48 kHz PCM16 path. The native branch is an explicit constructor and has no hardware side effects. [Decoder](../../board/src/flac.rs)

## Bit-exact comparison

The local originals under `target/hires` were decoded independently by the libFLAC CLI and the Rust decoder. The test compares both channels of every frame, including the low eight bits of every source sample and the eight zero bits of slot padding. It asserts matching EOF and source frame counts. Both originals have an unset STREAMINFO MD5. The comparison uses the PCM itself.

| Original | Depth | Native stereo frames matched |
| --- | ---: | ---: |
| `88200.flac` | 24-bit | 14,985,173 |
| `96000.flac` | 24-bit | 16,416,000 |

Synthetic tests cover 16- and 24-bit alignment at both high rates, signed extremes, short reads and output buffers, stereo decorrelation, wasted bits, and withholding a corrupt or out-of-range frame. Run from the repository root. [FLAC tests](../../board/tests/flac_decode.rs)

```sh
CARGO_TARGET_DIR=target/exp-native-flac cargo test --offline --locked \
  -p echolab-board --release --test flac_decode -- --include-ignored
```

The board test suite passed on baseline `bec5a80` with the FLAC changes applied. An isolated Thumb player build also passed the offline memory-layout check. Its Virtual Nano cadence replay with a 2,700 µs CMD17 delay matched all 62,416 legacy PCM16 frames through EOF with zero FIFO deadline breaches.

## Remaining Nano qualification

Two 32-bit slots per frame require 5.6448 MHz BCLK at 88.2 kHz and 6.144 MHz at 96 kHz. The queue and transfer path must carry 705,600 and 768,000 bytes/s respectively. A 128-frame transfer gives 1.451 ms at 88.2 kHz or 1.333 ms at 96 kHz. A full 32-word FIFO gives about 181 µs and 167 µs of audio respectively.

Admitting the native output in the player requires a qualified exact-rate LRCK, BCLK and codec clock route, a wide queue and DMA handoff with verified ownership and final drain, and sufficient sustained decode throughput under SD, UI and USB load. Core B requires a proven startup, shared-memory ownership and bounded stop protocol before it can supply the queue. Prior 48 kHz fallback runs with high-rate originals reported decode starvation on Nano. Skipping the FIR removes that stage from the workload. The host comparison measures sample correctness, while sustained native timing and electrical output still require Nano verification. [Clock qualification](clocks.md) · [DMA qualification](../hardware/dma-audit.md) · [Prior high-rate results](../history/large-card.md) · [Stop lifecycle](player-stop.md)
