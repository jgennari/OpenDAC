# Opt-in native FLAC playback pipeline

[`native_pipeline::Track`](../../board/src/native_pipeline.rs) runs on Core A using `no_std`. It admits stereo PCM24 at 88.2 or 96 kHz through `Profile::from_stream`. Both channels keep their original sample order and rate. The worker publishes frame-validated, left-justified PCM32 through the mailbox. The scheduler converts each slot to the existing quarter-scale convention, retaining all 24 sample bits in bits 29–6 with sign extension. It accumulates 128-frame mailbox chunks into 480-frame transport blocks and preserves any unconsumed part of a mailbox chunk. Only the final partial DMA block is zero-padded. Keep output isolated, HP powered down and PCM manually muted for this bench path. Digital quarter-scale alone cannot qualify the physical level.

## Scheduling and teardown

1. Parse STREAMINFO and use the same profile for decoder, native I²S/codec setup and DMA timing. Configure the route under the verified 48 or 192 MHz APLL profile while the transport is idle, pads disconnected and codec isolated. Retain the I²S restore snapshot. Attach `dma::Playback` with private, coherent SYSRAM0 buffers, ordered MMIO and an advancing microsecond timer. Verify the storage ranges against the linked image, loader, stack, worker and other peripherals before a board trial. [Native codec](native-codec.md) · [DMA](audio-dma.md)
2. Split a fresh mailbox for the file size. Give Core B its worker endpoint and `NativeFlac` workspace. Give Core A the client endpoint, stopped `Playback` and CPU-owned `Staging` in `Track::new`. The first DMA submission occurs after two blocks are primed or when EOF confirms a shorter take. [Core B setup](decode-core.md)
3. Call `Track::poll` within the residual FIFO deadline. Each call consumes at most one mailbox chunk, copies at most one complete staged block to a transport-owned buffer, and services DMA. Interleave transport polls with `Track::poll_sd` on an `OwnedFat32<StreamingCard<_>>`. The SD path advances one CMD17 phase or FIFO burst per invocation. It leaves the mailbox request pending until it can supply bytes or report an error. Reserve `poll_fat` for a backend whose sector reads fit the deadline. [SD scheduling](sd-rearm.md)
4. EOF drains queued PCM and the DMA driver's silent guard, then stops and clears TX. Stop requests worker cancellation and suppresses further source I/O and DMA rearm. Source or decode errors, transport faults and queue starvation enter the same abort path. Keep the transport clocked and preserve buffer reservations on `HaltFault`. `retry_halt` resumes the abort after the backend has checked the hardware and timebase. `Complete` confirms DMA idle and terminal mailbox status. `halted_outcome` lets a session begin independent Core B retirement after an acknowledged DMA abort, even if the mailbox is still nonterminal. Retire Core B before reusing its arena or stack. Shut down the streaming SD card after storage polling ends to discard a pending CMD17. Run codec recovery, disconnect pads and restore I²S and clock state only at the required safe boundaries. [Stop evidence](player-stop.md)

A 480-frame DMA block takes 5.442 ms at 88.2 kHz and 5.000 ms at 96 kHz. Sixteen residual 32-bit slots give about 91 or 83 µs to rearm, respectively. The scheduler's two DMA blocks, one staging block and two mailbox chunks hold up to 1,696 frames in aggregate, about 19.2 or 17.7 ms. Actual headroom can be lower because some capacity is in flight or carries an incomplete block. The decode workspace, mailbox, staging and DMA buffers total 52,544 bytes on the host (37,888 + 3,136 + 3,840 + 7,680 bytes) before decoder state, stacks and FAT/SD scratch. A decoded FLAC frame can contain 4,608 samples per channel. Measure the worst decode gap between successive decoded frames because a high average decode rate can still exhaust the queue at a frame boundary.

## Host evidence

The integration harness runs the real decoder, worker and mailbox, staging and DMA driver with modeled peripheral registers. It checks programmed DMA addresses, word count, channel ownership and alternation, verifies the muted codec setup at each rate, and compares every staged DMA frame with an independent FFmpeg decode after the same quarter-scale shift. The harness advances a virtual clock in 32 µs ticks and interleaves worker polls with fragmented memory reads. The separate APLL transition check exercises the playback and idle states in a quiet modeled window. The playback tests use the loader-parent I²S route.

| Original | Source frames | DMA blocks including guard | Audio duration | Host elapsed | Real-time multiple |
| --- | ---: | ---: | ---: | ---: | ---: |
| `target/hires/88200.flac` | 14,985,173 | 31,221 | 169.900 s | 1.044 s | 162.7× |
| `target/hires/96000.flac` | 16,416,000 | 34,201 | 171.000 s | 1.095 s | 156.2× |

Both files matched every stereo frame with zero modeled underflows. Timings are Apple M1 Max release-build wall times for the integrated simulation and sample comparison, excluding the independent FFmpeg decode and file load. The synthetic tests cover a short final DMA block, first-frame CRC rejection, source read failure, software starvation, Stop before rearm, and failure to halt followed by recovery. They also reject invalid DMA spans and exercise DMA rearm during a 6 ms simulated CMD17 data stall.

```sh
export CARGO_TARGET_DIR=target/exp-native-pipeline
cargo test --offline --locked --release -p echolab-board --test native_pipeline -- --include-ignored --nocapture
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi --features live-flac
```

## Nano qualification still open

The regular player retains its existing route. A qualified backend needs verified Core B reset release and retirement, an ownership-checked SRAM layout mapped consistently on both cores, a DMA visibility and request-paced muted TX proof, and measured loop timing with real SD and UI load. The native I²S setup accepts the verified loader or 192 MHz playback APLL profile and prescales the latter by four before the fractional divider. Measure both LRCK/BCLK pairs, codec ASP status and sample alignment under the accelerated profile, confirm Stop and EOF shutdown, then establish physical mute and output levels before audible playback. Host throughput and modeled register state establish sample and scheduler behavior only. [PLL](playback-clocks.md) · [DMAC bring-up gates](../hardware/dma-audit.md#verification-gates) · [High-rate playback history](../history/large-card.md)
