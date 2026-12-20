# Disconnected-pad finite LLP bench

The standalone 64 KiB `live-dma-trial` monitor provides a separate TXL2 diagnostic command alongside TXD1. TXL2 is available only in that opt-in diagnostic build. An attempt consumes one rate slot per boot for TXL2. TXD1 has its own rate slots and cached report. Run CALB first when qualifying both diagnostics on one boot. Either TX diagnostic prevents a subsequent CAL launch, and either TX quarantine blocks both diagnostics and software Loader return. A pending Loader reset blocks both TX starts and CALB while cached reports remain available. The monitor also checks quarantine before executing a scheduled reset.

Use a fixture with both I²S1 pad routes disconnected. The firmware checks both pinmux routes, CAL reset, clock and reset accessibility, transport idle state, and IRQ masks before arming. It keeps the inherited 48 MHz parent and takes and restores the I²S route snapshot. The fixture stays isolated through cleanup. A halt or rollback that cannot be verified quarantines the transport until separately qualified recovery.

At 88.2 or 96 kHz, one channel-5 enable submits 480, 401 and 463 source frames followed by 480 silent frames. Left and right words carry distinct markers, and each source frame identifies its block and position. TX starts after FIFO prefill. Core A reads SysTick for 12 ms before resuming transport service, spanning the first two LLP boundaries at either rate. This gap uses the inherited timebase. The firmware records one whole-chain terminal event, the exact source count, sampled FIFO occupancy, time to FIFO empty, DMA errors, and TX status. It allows 30 ms for transfer service and a separate bounded halt. A successful report also requires one arm, verified idle state, intact canaries and all four PCM slots unchanged, and route rollback. The time check uses 1,824 total frames and a ±5% tolerance.

The guarded SYSRAM0 span is `[0x03022000, 0x03025ca0)` and occupies 15,520 bytes. It starts above the existing decoder workspace at `0x03021c00` and ends below RX at `0x03050000`. The two guards occupy 32 bytes apiece. Payload starts at `0x03022020`, the four 24-byte descriptors at `0x03025c20`, and the upper guard at `0x03025c80`. Both this range and the original TXD1 pool are reserved while their DMA ownership is ambiguous.

This reservation is for the standalone monitor. TXL2 checks that VTOR selects the standalone monitor vectors before touching the arena, and the diagnostic build rejects stock, legacy-menu and audio-startup combinations. VTOR, CAL reset and the clock snapshot establish neither the identity of the installed Loader nor its physical RAM ownership. The pinned 1.6.0 slot's descriptor union overlaps this arena in M12/M19/M39/M40 BSS and M33/M60 initialized data. The reservation is outside the decoded NandBoot2 sample body. The instrumented 1.4.0 and 1.5.0 Loader fixtures reached the standalone entry without writing the span on the modeled path. Before any hardware start, establish that the one-module Loader handoff has relinquished the entire span and no stock module, Loader state, or other master still owns it. Stock, hybrid, and unverified handoffs are outside this bench's scope. [Stock placement audit](driver-layout.md) · [Loader handoff replay](loader-compat.md)

## Live protocol

Request version 1, opcode `0x16`, little-endian sequence, little-endian rate at bytes 4–7, sub-opcode `0x4c` at byte 8, then 55 zero bytes. Rate 0 reads the cached TXL2 result. All-zero bytes 8–63 select the existing TXD1 protocol.

A reply echoes sequence with opcode `0x96`, magic `TXL2` at bytes 4–7, and 14 little-endian u32 fields. The layout follows TXD1, with the completion word counting whole-chain terminal events. On success, the detail word measures cycles deliberately spent without transport service after XFER starts. For a failed halt it contains the controller's halt stage. On either diagnostic, detail bits 31, 30 and 29 respectively identify guard, payload and descriptor integrity failures. These bits latch quarantine even when the route was restored and the reply retains a primary DMA error. The descriptor audit checks immutable address, link and control words and allows only CTL_H count/DONE to change. The count must remain within the programmed beat count. Status updates are disabled and the sixth word must remain zero.

The [host decoder](../scripts/dma_linked_bench.py) checks the reply and preserves it in JSON. A separately authorized fixture session can use `--isolated-device RATE` to send one Start, or `--status` to read the cache.

## Offline verification

```sh
export CARGO_TARGET_DIR="$PWD/target/epic020/bench-build"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true
cargo build --offline --locked --release -p echolab-board --bin menu --features live-dma-trial --target thumbv7m-none-eabi
elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
target/board-venv/bin/python -B board/hello/live_dma_linked_verify.py "$elf"
target/board-venv/bin/python -B board/hello/live_dma_trial_verify.py "$elf"
```

The ELF replay follows the programmed LLPs, consumes each stereo word through a modeled FIFO, and compares all 3,648 words with the marker fixture and silent tail. It verifies one arm, both unattended boundaries, terminal retirement and restoration in the model, and diagnostic refusals and stop paths.

The firmware source count is the total staged count reported after whole-chain retirement. The memory check reads the original PCM buffers after cleanup. It observes neither the DMA fetch sequence nor the transmitted markers. Reordered blocks, paired omissions and duplicates, channel swaps, and some short gaps can all preserve the source count, memory and aggregate timing.

The reported cycles span the XFER start write through the first observed empty FIFO after terminal retirement. FIFO empty can precede the final bits on the wire. The tolerance is relative to the inherited SysTick clock, includes observation latency and corresponds to roughly 91 frame periods at either programmed rate. A stray initial seed frame or a short timing or data error can pass. The gap records a deliberate absence of foreground service. A hardware report has no timestamps for the individual descriptor boundaries.

TX status latches TXUI through the terminal event acknowledgement and the chain's immediate status sample. Later drain may exhaust the silent tail before TX stops. That later occurrence is outside the in-batch underrun check. The replay injects TXUI at terminal retirement with TXUIE masked and verifies that the bit survives cleanup in the report. The model assumes TXUI can latch with TXUIE masked. Verify that behavior with an induced underrun on the isolated fixture before relying on a clean hardware status word.

Qualifying the transport requires an independently timed capture on a fixture isolated from the DAC and amplifier. Compare every captured stereo word, including the silent tail, to the expected markers and measure LRCK and BCLK independently. Verify descriptor writeback and halt behavior on that fixture. No hardware results are included here. Read the existing [TXD1 procedure](dma-trial.md) and [finite chain contract](dma-chain.md) before a fixture run.
