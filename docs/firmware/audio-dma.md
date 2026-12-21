# Opt-in Nano I²S transmit DMA

The [driver](../../board/src/i2s/dma.rs) transports stereo audio at the existing 48 kHz rate and at native 88.2 and 96 kHz. The three rates use normal master I²S with 32-bit left and right slots. PCM16 occupies bits 31–16 of each word. Native PCM24 occupies bits 31–8. The driver accepts prepacked slots from a decoder or converts signed samples supplied by the caller. The default menu continues to use polled playback.

## Register evidence

The RKNanoD TRM chapters 8 and 13 and stock 1.6.0 agree on DMAC1 at `0x60000000`, I²S1 TX on request 2 and the fixed destination `0x40030024`. The driver claims channel 5 only when all six channels are idle. Stock prefers that channel and uses `0x00909124`, `0x00000840` and `0x00001007` for CTL low and CFG low/high. The driver sets CTL bit 0 to generate raw completion, masks the five interrupt outputs for channel 5 and acknowledges that channel's events only. A direct block uses a null LLP and 960 word transfers. The TX DMA request watermark is 16 words, consistent with the bit set on the stock start path. The driver uses TRM CHENREG write-enable bits, checks raw error and requires both channel disable and raw transfer completion before normal block reuse. [Stock disassembly and TRM cross-check](../hardware/i2s.md#reproduce-locally) · [DMA register audit](../hardware/dma-audit.md#controller-and-request-mapping)

The recorded USB Loader handoffs showed six idle channels, disabled DMA, cleared events and accessible registers. The adapter checks the CRU gates and resets before reading each peripheral and checks that both peripherals are idle. Those checks complement the caller's requirement for exclusive ownership across both cores. [Recorded USB Loader handoffs](../hardware/dma-audit.md#usb-loader-handoff)

## Integration

1. Configure the rate-specific SoC clock and codec while the output is isolated. Supply normal master 64-BCLK I²S with `TXCR=0x401f`, ordered volatile `Registers`, a wrapping microsecond clock and private DMA-visible SYSRAM0 storage. A `Buffers` allocation is two 480-frame blocks, totaling 7,680 bytes. Reserve this memory explicitly, outside the stack and worker allocations. `Playback::attach` validates the addresses and idle register state. Its safety contract also requires identity mapping and coherency.
2. Call `start` and prime the queue. Feed `enqueue_pcm16`, `enqueue_pcm24` or `refill_slots` only as space permits. Keep the remainder of a partially accepted input for the next block. Aggregate partial source chunks before queuing unless padding is intended. The first `service` arms DMA. The serializer starts once the FIFO reports at least eight words. Subsequent service calls poll raw status and rearm the next buffer. A missing ready block inserts silence and reports `Underflow`. The caller may end the track on that signal. Keep file and UI work outside the service deadline.
3. At EOF, call `finish` and service to `Stopped`. The last audio block is followed by a full silent block so that the final audible slot clears the serializer before FIFO empty is used to stop TX. `Counters::frames` counts completed source frames and excludes padded or substituted silence. For Stop or a fault, mute externally and call `abort` until it confirms cleanup. Abort suppresses rearm, requests suspend, waits for the DMAC FIFO to empty, disables the channel and then stops and clears I²S. A timeout leaves the source reserved. Keep the DMA and I²S clocks live while retrying. Channel 5's event masks stay masked. The saved I²S DMA/IRQ controls and DMAC global enable are restored on successful cleanup.

## Verification and remaining work

### Stop during prefill

Keep the codec manually muted and the output isolated before calling `Playback::abort`. If Stop arrives after submission and before TX start, the I²S FIFO can be above its request watermark while the DMAC FIFO still holds words. Chapter 8 of the RKNanoD TRM documents `CH_SUSP` as stopping source transfers and `FIFO_EMPTY` as the channel FIFO status. Chapter 13 documents the TX request threshold and serializer start. These fields permit a bounded muted drain using the same TX start command as normal playback. [DMA request and suspend evidence](../hardware/dma-audit.md#controller-and-request-mapping)

Abort confirms suspend before starting TX. It starts TX only when the channel is enabled, its FIFO is still occupied, TX is stopped and the I²S TX request remains enabled. Stop before submission or with an empty DMA FIFO needs no serializer start. Keep polling `abort` through `Ok(false)`. Once the DMA FIFO empties, the driver disables the channel and confirms disable before stopping TX and clearing the I²S FIFO. `Ok(true)` confirms cleanup and permits queue reuse. `Error::Halt` after 2 ms leaves playback faulted and its source reserved. Keep clocks and isolation in place across retries. If progress never resumes, retain the reservation until separately qualified recovery succeeds. The driver's automatic fault cleanup and destructor cannot start TX. The native session already keeps output isolated and polls the same `abort` API.

The register-model regressions cover no-submission Stop, empty-FIFO Stop, delayed prefill drain, rejected suspend, missing requests, rejected TX start, stalled drain and retry after failure. The muted path still needs a Nano test at both native rates. Capture suspend acknowledgement, the resumed request, DMA FIFO empty, channel disable and I²S clear in order. Confirm silence throughout and measure the drain against the 2 ms deadline. The TRM does not guarantee that a suspended transaction will finish, so a missing request or failed drain still requires quarantine or separately qualified recovery.

### Transport checks

The host register model exercises exact channel programming, stale event clearing, startup prefill, alternate-block handoff, 16-bit and 24-bit slot layout, short-block padding, queue underflow, finite EOF drain, timeout wraparound, hardware error, serializer underrun and failed halt recovery. The local recording test decoded the first 9,617 frames of each original 24-bit stereo FLAC with libFLAC, sent them through the buffer handoff, and compared both slot words byte for byte against the PCM. The recordings' metadata reported 88,200 and 96,000 Hz respectively. The Cortex-M3 library check with `live-player` passed.

The full host native pipeline also matched the DMA-bound PCM against FFmpeg for 14,985,173 frames at 88.2 kHz and 16,416,000 frames at 96 kHz, with zero queue underflows in the register model. [Native pipeline recording test](../../board/tests/native_pipeline.rs)

```sh
export CARGO_TARGET_DIR=target/exp-dma-prefill
cargo test --offline --locked -p echolab-board --lib i2s
cargo test --offline --locked -p echolab-board --lib real_24_bit_slot_handoff -- --ignored
cargo test --offline --locked -p echolab-board --test native_pipeline both_originals_match_independent_pcm_at_dma_boundary -- --ignored
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi --features live-player
```

At 88.2 and 96 kHz each 480-frame block lasts about 5.44 and 5.00 ms. Sixteen queued words represent about 91 and 83 µs respectively. The measured FIFO occupancy at DMA completion will determine the actual rearm budget. A muted hardware trial needs to verify the reserved SYSRAM0 addresses and data on the wire, DMA before TX start, raw completion and fault behavior with IRQ outputs masked, stop/clear sequencing, and worst-case rearm under concurrent Core B, SD and UI work. Check clock and DAC sequencing at both rates and exercise repeated start, Stop, EOF, and fault cleanup before enabling native menu playback.
