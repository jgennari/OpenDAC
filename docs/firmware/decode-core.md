# Core B native FLAC offload

The board library implements the polling worker, input and PCM ownership, a
native FLAC adapter, and a Cortex-M3 reset trampoline with a minimal RAM
marker probe. The Live Player does not launch Core B. The offload has no
clock, reset, power or hardware-mailbox side effects.

## Integration

- Core A parses `StreamInfo` and validates that the selected rate and bit depth
  are supported by its clock, codec and transport configuration. Initialize a
  fresh `Mailbox` in aligned coherent SRAM. `split(file_size)` returns the
  sole `Client` and `Worker` for the track. Move the worker and a
  `NativeFlac::new(info, file_size, workspace)` into the Core B launch
  context. Core B exclusively owns its decoder and 37 KiB scratch.
- Core B loops on `Worker::poll`. It may wait on an input response or two
  full PCM slots. Polling requires an advancing Core B clock. An IRQ-based
  wakeup needs its own qualified interrupt and lost-wakeup protocol.
- Core A calls `Client::poll_input` with one bounded SD/FAT poll. Zero bytes
  preserves the request, a positive count publishes that many bytes, and a
  source error latches a worker fault. The request covers at most 1 KiB and
  stays within the file. The adapter handles partial metadata headers and
  short sector reads. SD, FAT and media-change handling stay on Core A.
- Core A calls `Client::poll_pcm`. Each accepted block carries one to
  128 stereo frames, left first, in native-rate 32-bit I²S words. Signed
  24-bit PCM occupies bits 31:8. The callback copies the data to a
  transport-owned buffer and returns true, or returns false under backpressure.
  DMA may retain its transport buffer until channel completion. The mailbox
  releases its block at callback return and the worker can then overwrite it.
- For EOF, sample `Client::status` before checking the PCM queue. Once it
  reports `End` and the queue is empty, complete transport and FIFO drain.
  On Stop, media failure, USB switch or Loader return, inhibit new PCM
  handoffs, request worker stop and independently drain or quiesce DMA and
  the FIFO as required by the stop path. A terminal worker status confirms
  the worker will no longer touch the mailbox. Worker retirement or
  confirmed reset is required to reclaim the launch context, workspace and
  stack. Preserve reservations on a timeout or an unconfirmed reset.

The input cell advances from free to requested, then ready or source fault.
Core A may mutate it only in the requested phase. Each PCM slot hands off
from writable on Core B to readable on Core A, with release/acquire
ordering in both directions. Separate producer and consumer indices preserve
FIFO order across wraps. A new split requires exclusive access to the
mailbox, with both previous endpoint owners retired.

## Bringup evidence

- Figure 2-1 of the RKNanoD TRM maps CAL address zero to HIGHRAM0 and
  the same bank at `0x01000000` on the system core. It also maps SYSRAM
  into both cores' address spaces. The code uses CAL's reset-vector fetch
  at zero. It requires proof that the relevant loader and execution state
  leaves the corresponding SRAM, bridge and core available. [RKNanoD TRM](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=17)
- The TRM documents CAL reset in `CRU_SOFTRST3_CON` (`0x401800cc`,
  bit 2, upper-half write mask), CAL HCLK gating in
  `CRU_CLKGATE0_CON` (`0x40180080`, bit 2), and power state in
  `PMU_PMU_PWRDN_ST` (PMU + `0x10`, bit 1). Those fields identify items
  for a handoff snapshot. A release sequence still needs to account
  for the high-domain matrix, SRAM interfaces, bridge and clock source.
  [RKNanoD TRM, CRU](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=53)
- Nanite's stock-coupled FLAC chaining uses Core B, mailbox traffic and two
  alternating PCM buffers. Its command numbers, stock RAM addresses and
  simulated clock profile apply to that firmware. The worker here polls
  its own shared-RAM mailbox and needs no hardware-mailbox IRQ.
  [Nanite playback chaining](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/play/chain.c#L1-L23) · [Clock policy](clocks.md)

## Steps for an opt-in board image

1. Capture inherited CAL reset and high-domain power, gate and bridge
   state on the exact loader handoff. Verify both cores see coherent SRAM
   at the shared address, and confirm ownership before repurposing it.
   Reserve link-time regions and verify the resulting ELF and loader
   layout. A candidate within HIGHRAM0 reserves the first 4 KiB for
   vectors and reset arguments, the next 8 KiB for the B stack, 4 KiB for
   mailbox and launch context, and the next 37 KiB for decoder scratch.
   The stack and context budgets need linker assertions and runtime stack
   high-water measurement. Keep the DMA blocks in their separately proven
   memory. [Player memory budget](../history/player-budget.md) · [DMA audit](../hardware/dma-audit.md)
2. Link a quiet test personality with `boot::image_for` and
   `boot::probe_entry` in code executable by both cores. With Core B
   confirmed held in reset and the relevant SRAM available, initialize a
   shared zero `AtomicU32` and copy the 258 vector/context words to
   `boot::VECTOR_BASE`. Call `boot::synchronize_before_release` before the
   qualified board reset release. Poll the probe marker with acquire
   ordering and a deadline. Validate repeated reset, failure recovery and
   return to the loader before using the worker.
3. Replace the probe entry with a trampoline target that takes the worker
   and decoder context in R0, polls through terminal status and parks.
   Keep the context in shared initialized RAM. Observe the worker transition
   from `Starting` to `Running` before admitting PCM transfers. Repeat
   reset and initialize fresh endpoints for a new track. Choose silence and
   leave buffers reserved if a start or retirement deadline expires.
4. Connect the foreground player to the worker using the native SD, I²S
   clock/codec and DMA paths. Qualify sustained refill at 88.2 and 96 kHz
   against fragmented media, concurrent UI, tails and Stop/USB/Loader
   transitions. Check measured MCLK/LRCK, channel alignment, PCM capture,
   underruns, timebase and watchdog behavior before enabling the profile.
   [Graceful Stop](player-stop.md)

## Verification

Host tests exercise fragmented input, ring backpressure and FIFO order,
cross-thread ownership, Stop with queued PCM and a pending read, reuse,
source faults, native PCM and frame validation. The optional full-file
test compared all 14,985,173 frames at 88.2 kHz and 16,416,000 frames at
96 kHz against the reference `flac` CLI at 24-bit precision. The board
library compiled for `thumbv7m-none-eabi`. A linked probe executed its
reset trampoline in a Cortex-M emulator, passed R0 and published `CALB`
with interrupts masked. The emulator supplied the CAL SRAM alias and
reset-vector entry. Physical clock/reset sequencing, shared-memory
visibility and realtime playback remain hardware qualification work.

```sh
CARGO_TARGET_DIR=target/exp-decode-core cargo test --offline --locked -p echolab-board --lib decode_core::
CARGO_TARGET_DIR=target/exp-decode-core cargo test --offline --locked --release -p echolab-board --lib real_high_rate_flac_mailbox -- --ignored
CARGO_TARGET_DIR=target/exp-decode-core cargo build --offline --locked -p echolab-board --lib --features live-flac --target thumbv7m-none-eabi
```
