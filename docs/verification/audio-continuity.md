# 96 kHz DMA continuity model

The [paced host regression](../../board/tests/audio_continuity.rs) shows how a foreground pause can exhaust I²S1 TX between direct DMA blocks even when the next source block is ready. The finite linked driver crosses two such pauses with one channel enable and emits all source slots and its full silent tail in order.

## Pacing and register model

At 96,000 stereo frames/s the serializer consumes 192,000 32-bit slots/s. A 480-frame block covers 5 ms. Thirty-two FIFO words cover at most 166.67 µs of payload and 16 words cover 83.33 µs. The model represents time in units of 1/24 µs, with exactly 125 ticks per slot. When time advances, it consumes each due slot before allowing the CPU's next register access. This preserves all slot events inside a foreground pause.

The register model uses a 32-word FIFO and grants idealized bursts of up to eight words while TX request 2 is enabled and occupancy is at or below the programmed 16-word watermark. Direct transfers use the source address and count the driver writes to channel 5. The linked path follows the driver's actual LLI words and reads its payload from a separate simulated RAM map populated before channel enable. Completion occurs after the last word of a terminal block reaches the FIFO. The serialized stream records each occupied slot and each request for an empty slot separately from the sticky underrun bit. [DMA register evidence](../hardware/dma-audit.md#controller-and-request-mapping)

## Results

Foreground service runs every simulated microsecond outside the pauses. Each 600 µs pause covers a block handoff. The windows are 4,700–5,300 µs and 9,700–10,300 µs after submission, with each end time excluded.

| Run | Observed behavior |
| --- | --- |
| Direct with continuous foreground service | Two handoffs preserve the exact left/right marker sequence. |
| Direct with either pause in isolation | The active transfer retires during the pause. The FIFO emits the remaining source slots, then underruns before the next call to `Playback::service_latched`. A successor block is queued, and the source underflow counter stays at zero. |
| Finite chain with both pauses | Channel 5 is enabled once. Each paused handoff fetches its successor LLI during the pause. The model receives 1,477 exact source frames (three full blocks and a 37-frame last block), followed by 480 silent frames. The driver reports 1,477 frames at completion and stops TX. |

Every empty slot request in the chain test occurs after the entire silent tail. The drain guard keeps TX running briefly after the FIFO reports empty to allow a possible in-flight stereo frame to leave. The trace retains those terminal empty-slot requests. This test exercises interior handoffs. The finite chain still requires foreground service for startup and terminal cleanup. Its first terminal observation can report an underrun if delayed until after the FIFO empties.

## Evidence limits

The model assumes exact clock cadence, immediate accepted DMA bursts and descriptor fetch, coherent RAM snapshots and ordered MMIO. It does not model AHB contention, the DMAC's internal FIFO, descriptor writeback, shift-register timing, clock accuracy or the DAC path. The historical 444/442 µs play-tick gaps establish that long software gaps occurred. Their phase relative to DMA retirement and FIFO occupancy remains unknown. DMA completion cadence also leaves actual LRCK and the cause of the audible crackle on “Here” unresolved. Independent Nano HW1.0.0 capture would need to establish LRCK, BCLK and exact SDOUT continuity at the same stalled handoffs, alongside FIFO, DMA and underrun observations.

```sh
CARGO_TARGET_DIR="$PWD/target/epic020/pacing-build" \
  cargo test --offline --locked -p opendac-board --test audio_continuity
```
