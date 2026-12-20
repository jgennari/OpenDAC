# Disconnected-pad finite LLP bench

The standalone 64 KiB `live-dma-trial` monitor provides a separate TXL2 diagnostic command alongside TXD1. TXL2 is available only in that opt-in diagnostic build. An attempt consumes one rate slot per boot for TXL2. TXD1 has its own rate slots and cached report. Run CALB first when qualifying both diagnostics on one boot. Either TX diagnostic prevents a subsequent CAL launch, and either TX quarantine blocks both diagnostics and software Loader return. A pending Loader reset blocks both TX starts and CALB while cached reports remain available. The monitor also checks quarantine before executing a scheduled reset.

Use a fixture with both I²S1 pad routes disconnected. The firmware checks both pinmux routes, CAL reset, clock and reset accessibility, transport idle state, and IRQ masks before arming. It keeps the inherited 48 MHz parent and takes and restores the I²S route snapshot. The fixture stays isolated through cleanup. A halt or rollback that cannot be verified quarantines the transport until separately qualified recovery.

At 88.2 or 96 kHz, one channel-5 enable submits 480, 401 and 463 source frames followed by 480 silent frames. Left and right words carry distinct markers, and each source frame identifies its block and position. TX starts after FIFO prefill. Core A reads SysTick for 12 ms before resuming transport service, spanning the first two LLP boundaries at either rate. This gap uses the inherited timebase. The firmware records one whole-chain terminal event, the exact source count, sampled FIFO occupancy, time to FIFO empty, DMA errors, and TX status. It allows 30 ms for transfer service and a separate bounded halt. A successful report also requires one arm, verified idle state, intact canaries and all four PCM slots unchanged, and route rollback. The time check uses 1,824 total frames and a ±5% tolerance.

## SRAM reservation and handoff

TXL2 reserves `[0x0301a000, 0x0301dca0)` in SYSRAM0, wholly inside the existing player's compressed PCM ring `[0x03019400, 0x03021400)`. The standalone monitor leaves that ring unused. The 15,520-byte reservation contains two 32-byte guards, PCM starting at `0x0301a020`, and four 24-byte descriptors starting at `0x0301dc20`. The upper guard starts at `0x0301dc80`. The linker enforces the ring bounds and the standalone build profile. The ELF carries a single RX load and the monitor explicitly initializes the arena. An unconfirmed halt quarantines the reservation through the rest of the boot.

| Owner | Address range |
| --- | --- |
| Core A descending stack | `[0x03003000, 0x03004000)` |
| Boot scratch, including TXD1 pool and diagnostic handoff state | `[0x03004000, 0x03008000)` |
| CALB SYSRAM0 marker and Core A alternate command stack | `[0x03007fe0, 0x0300a000)` |
| Player USB workspace | `[0x03010000, 0x03010800)` |
| CALB vectors and Core B stack (HIGHRAM0) | `[0x01000000, 0x01001000)` |
| Decoded NandBoot2 body | `[0x0304a000, 0x0304e494)` |
| Monitor RX | `[0x03050000, 0x03060000)` |

TRM figure 2-1 gives SYSRAM0 the same address range on both cores with either SYS remap setting. CAL address zero aliases HIGHRAM0, outside SYSRAM0. The prior physical 152 KiB Player FLAC retest used the same ring after `FlacArena::poll` wrote and verified a distinct pattern in every word of the codec arena. TXL2 now checks a distinct pattern at every word in its own reservation before clearing and arming it. A readback mismatch quarantines both TX commands and Loader return before any DMA arm. These results cover SYSRAM0 CPU addressing and the checked ranges. DMA-side address visibility and descriptor writeback remain fixture measurements. [Core memory map](core-qualification.md) · [Physical Player FLAC retest](player-stop.md#physical-direct-output-retest)

The pinned 1.6.0 stock descriptor union overlaps the new span in M7/M11/M16/M19/M20/M39/M40 BSS. Use the standalone one-module slot on the previously exercised USB Loader reset path. The instrumented 1.4.0 and 1.5.0 fixtures executed the application load loop and made no writes into this arena. Both consumed one RX transfer of 65,536 bytes, made no data or BSS transfer, and reached the monitor with SP `0x03004000` and VTOR `0x03050000`. The lowest modeled Loader SRAM write was `0x0304a000`. The fixtures represent the same decoded loader and omit earlier boot and real storage and cleanup. The operator must establish the running standalone slot and quiet handoff before starting. The monitor checks its VTOR, CAL reset and transport quiescence. Stock, hybrid, cold boot and unverified Loader paths are outside this qualification. [Stock placement audit](driver-layout.md) · [Loader handoff replay](loader-compat.md)

## Live protocol

Request version 1, opcode `0x16`, little-endian sequence, little-endian rate at bytes 4–7, sub-opcode `0x4c` at byte 8, then 55 zero bytes. Rate 0 reads the cached TXL2 result. All-zero bytes 8–63 select the existing TXD1 protocol.

A reply echoes sequence with opcode `0x96`, magic `TXL2` at bytes 4–7, and 14 little-endian u32 fields. The layout follows TXD1, with the completion word counting whole-chain terminal events. On success, the detail word measures cycles deliberately spent without transport service after XFER starts. For a failed halt it contains the controller's halt stage. On either diagnostic, detail bits 31, 30 and 29 respectively identify guard, payload and descriptor integrity failures. These bits latch quarantine even when the route was restored and the reply retains a primary DMA error. The descriptor audit checks immutable address, link and control words and allows only CTL_H count/DONE to change. The count must remain within the programmed beat count. Status updates are disabled and the sixth word must remain zero.

The [host decoder](../scripts/dma_linked_bench.py) checks the reply and preserves it in JSON. A separately authorized fixture session can use `--isolated-device RATE` to send one Start, or `--status` to read the cache.

## Offline verification

```sh
export CARGO_TARGET_DIR="$PWD/target/txl/memory-build"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true
cargo build --offline --locked --release -p echolab-board --bin menu --features live-dma-trial --target thumbv7m-none-eabi
elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
target/board-venv/bin/python -B board/hello/live_dma_linked_verify.py "$elf"
target/board-venv/bin/python -B board/hello/live_dma_trial_verify.py "$elf"
for raw in target/ref/NANO_*.img.raw; do
    target/board-venv/bin/python -B board/image/loader_check.py "$raw" "$elf" --profile menu64
done
```

The ELF replay checks the linked runtime ranges and enforces the 4 KiB Core A stack budget. It follows the programmed LLPs, consumes each stereo word through a modeled FIFO, and compares all 3,648 words with the marker fixture and silent tail. It verifies one arm, both unattended boundaries, terminal retirement and route restoration. It also exercises the aliased-word refusal, CALB and Loader exclusions, and diagnostic stop paths.

The firmware source count is the total staged count reported after whole-chain retirement. The memory check reads the original PCM buffers after cleanup. It observes neither the DMA fetch sequence nor the transmitted markers. Reordered blocks, paired omissions and duplicates, channel swaps, and some short gaps can all preserve the source count, memory and aggregate timing.

The reported cycles span the XFER start write through the first observed empty FIFO after terminal retirement. FIFO empty can precede the final bits on the wire. The tolerance is relative to the inherited SysTick clock, includes observation latency and corresponds to roughly 91 frame periods at either programmed rate. A stray initial seed frame or a short timing or data error can pass. The gap records a deliberate absence of foreground service. A hardware report has no timestamps for the individual descriptor boundaries.

TX status latches TXUI through the terminal event acknowledgement and the chain's immediate status sample. Later drain may exhaust the silent tail before TX stops. That later occurrence is outside the in-batch underrun check. The replay injects TXUI at terminal retirement with TXUIE masked and verifies that the bit survives cleanup in the report. The model assumes TXUI can latch with TXUIE masked. Verify that behavior with an induced underrun on the isolated fixture before relying on a clean hardware status word.

Qualifying the transport requires an independently timed capture on a fixture isolated from the DAC and amplifier. Compare every captured stereo word, including the silent tail, to the expected markers and measure LRCK and BCLK independently. Verify descriptor writeback and halt behavior on that fixture. Read the existing [TXD1 procedure](dma-trial.md) and [finite chain contract](dma-chain.md) before a fixture run.

## Physical 88.2 kHz result

The original Start and cache (`target/txl/capture/88200-cache.json`) reported `dma_deadline` and `halt_unconfirmed` at stage 3. Prefill and sampled peak were 24 words. The final I²S FIFO level, channel-enable value, DMA error and TX status read zero. The firmware counted zero terminal acknowledgements, skipped the post-halt memory audit and route restore, and quarantined the transport for that boot.

## Physical 88.2 and 96 kHz register results

On HW 1.0.0, the snapshot monitor reproduced the 88.2 kHz failure (`target/v02/capture/a88-{start,cache,snapshots}.json`). Both the pre-abort `TXLD` and halt-timeout `TXLH` snapshots read `RAW_TFR=RAW_BLOCK=0x20`, `RAW_ERR=CH_EN=LLP=0`, `CFG=0x840` (FIFO-empty and suspend bits low), `SAR=0x0301dc20` (end of the silent tail), `CTL_H=960` words, `XFER=1` and I²S FIFO level zero. The signature supports natural terminal retirement with the DMAC FIFO-empty bit low. The corrected driver requires the full tail witness for that case and invalidates it if software attempts to suspend the channel.

The corrected standalone monitor reported `complete` and `restored` once at each programmed rate. Start matched the cached report, and neither failure snapshot was present (`target/v02/capture/b88-*.json` and `b96-*.json`). Both runs reported 1,344 staged source frames, one terminal event, 24 prefill and peak words, zero DMA error and TX status, zero final FIFO and channel enable, and a 576,000-cycle foreground gap. The report passed the one-arm and memory checks.

| Programmed rate | SysTick cycles to observed empty FIFO | Nominal cycles |
| --- | ---: | ---: |
| 88.2 kHz | 993,038 | 992,653 |
| 96 kHz | 912,404 | 912,000 |

Both installs verified the primary candidate and stock secondary by readback and produced the expected RX64 startup proof over Live. The primary SHA-256 was `97e24be197ca19d6248cc745cf84f6a12186b7e03a92f5ec5c3cc0a0fe520a43` for the snapshot monitor and `a2d8c385a80a8ff9df5492284ba72f8a5353cda586117457b7b6e8e3a2c4eb30` for the corrected monitor. See `target/v02/install2.log`, `target/v02/chain-install.log` and `target/v02/dma.api`.

These results cover finite-chain register retirement and reported cleanup on the disconnected-pad fixture. The passing runs contain no raw terminal snapshot, so the FIFO-empty bit at acceptance was unobserved. Independent marker capture, LRCK/BCLK, induced underrun, descriptor writeback, physical fault recovery and live append qualification remain open.

## Read and replay diagnostic snapshots

From the repository root, read both caches on a snapshot-capable standalone monitor, including while quarantined. The reader issues only rate-zero requests.

```sh
python3 scripts/dma_linked_bench.py --snapshots > snapshots.json
python3 scripts/dma_linked_bench.py --replay snapshots.json
```

`TXLD` (selector `0x44`) captures the deadline before stopping and `TXLH` (selector `0x48`) captures an unconfirmed halt. Both caches belong to the latest claimed TXL2 attempt. They hold sequential raw register reads. The JSON preserves both 64-byte replies as hex and marks an all-zero payload with `present: false`. Older firmware that lacks these selectors causes the read to fail. Replay decodes the saved reply bytes offline.
