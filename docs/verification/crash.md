# Crash breadcrumb and fault mute

The IRQ player captures Core A exceptions routed to its default vector and Rust panics. It snapshots the stack pointers at entry, switches to an emergency stack, and commits the CPU record before accessing audio peripherals. It then attempts to stop I²S1 TX requests and the serializer, suspend and disable DMAC1 channel 5 if it targets I²S1 TX, and immediately mute both CS43131 channels if the codec wake pin and control bus permit a bounded transaction. The core then parks with interrupts masked. USB retrieval requires a subsequent successful boot into Control mode.

The [linker](../../board/player.ld) reserves SYSRAM0 `0x0300a000..0x0300b000` between the Core A process stack and the codec arena. No load segment or startup clear covers the breadcrumb. Startup resets a separate session-state word. The [foreground session owner](../../board/src/bin/player/session.rs) publishes its mode through `crash::set_session_mode`. The last committed record replaces the previous one. Its magic is written last, and the checksum detects incomplete or corrupted CPU records. Audio observations use a separate word with complementary halves so audio cleanup can update the record without changing the CPU checksum.

## Read and clear over USB Control

Use the standard 64-byte unnumbered HID feature transport and save the read reply before clearing it. HID libraries that require a report ID use zero as the ID, ahead of the 64-byte payload. Send a SET_REPORT and retrieve the response with GET_REPORT. The [protocol helper](../../src/device_protocol/crash.rs) provides Rust request and reply functions.

| Request byte 1 | Reply byte 1 | Operation |
| --- | --- | --- |
| `0x1a` | `0x9a` | Read the last committed breadcrumb. Repeating the read returns the same data. All-zero payload means no valid record. |
| `0x1b` | `0x9b` | Clear the commit marker. The acknowledgement payload is zero. Clearing is idempotent. |

Both requests have version 1 in byte 0, a little-endian sequence in bytes 2–3, and zeros in bytes 4–63. The reply echoes the sequence. Check it before using the reply. A crash reply has 15 little-endian words starting at byte 4.

| Word | Field |
| --- | --- |
| 0 | Bits 0–8 give the active exception number (IPSR). Bit 9 indicates a Rust panic. Bits 10 and 11 mark a captured exception frame and its PSP source. Bits 12–15 give the foreground mode: 0 startup, 1 USB Control, 2 Music, 3 USB DAC, 4 USB File, 5 Live Signal Tools, 6 SD remount, 7 quiescent. Bits 16–23 report audio observations. Bits 24–31 give record version 1. |
| 1–4 | `CFSR`, `HFSR`, `MMFAR`, `BFAR`. The address registers describe a fault address only when their respective `CFSR` validity bits are set (bits 7 and 15). |
| 5–6 | `MSP` and `PSP` as observed at entry. |
| 7–14 | `r0`, `r1`, `r2`, `r3`, `r12`, `LR`, `PC`, `xPSR` when the frame is available. On a panic, word 13 holds the panic entry's link register and the other seven words are zero. It is a return address that may point inside Rust's panic machinery. Keep the exact ELF for symbolication. |

Audio observation bits are relative to byte 6. Bits 0–2 mean TX running, TX DMA requests enabled, and channel 5 enabled with an I²S1 TX destination when sampled. Bits 3–4 mean the corresponding TX/request disable and DMA channel disable were observed. Bits 5–6 mean codec mute was attempted and confirmed by readback. Bit 7 means the peripheral cleanup phase began. A clear bit means that phase or observation is absent. The immediate halt path can leave residual FIFO data or a channel that refused to disable. The firmware parks without reusing its buffers.

A basic Cortex-M3 exception frame is read only with a recognized EXC_RETURN, an aligned 32-byte range inside the corresponding player stack, and clear stacking and unstacking error bits. A panic captures the entry link and stack pointers available after the linked Rust prologue. Faults before vector installation, failed hardware stacking or lockup before the handler runs can prevent capture. A secondary fault during peripheral cleanup can prevent the remaining cleanup and parking steps. The CAL worker has its own fault park and this record covers Core A only.

Retention depends on the SRAM bank remaining powered and the next loader leaving the page intact. The simulated warm handoff preserves the page explicitly. Power loss, loader or stock-firmware reuse of SYSRAM0 and actual reset-domain behavior can erase it. The codec readback verifies register state in the model. Physical reset retention, actual I²S/DMA quiescence on fault, and measured analog mute remain unverified.

## Reproduce offline

Build both profiles and use each linked ELF directly. Keep the hardware ELF private.

```sh
./scripts/player.sh virtual build
./scripts/player.sh hardware build --elf-only
node scripts/audit-player-panics.mjs \
  target/player/virtual/thumbv7m-none-eabi/release/player \
  target/player/hardware/thumbv7m-none-eabi/release/player

cargo test --offline --locked -p opendac device_protocol::crash
cargo test --offline --locked -p opendac-board --lib --features audio-engine-output-irq i2s::dma::
cargo test --offline --locked -p opendac-sim --lib linked_crash -- --ignored
NANO_RX="$PWD/target/player/hardware/thumbv7m-none-eabi/release/player" \
  cargo test --offline --locked -p opendac-sim --lib linked_crash -- --ignored
cargo test --offline --locked --release -p opendac-sim --test dual_core mp3 -- --ignored
```

The [linked regression](../../sim/src/nano/crash_tests.rs) injects a Cortex-M3 HardFault with a PSP frame and checks CPU registers, both stack pointers, the SCB status snapshot, restart retention, malformed-clear rejection, and read and clear through EP0. A second regression enters the linked Rust panic routine during modeled 96 kHz FLAC playback, confirms the terminal park, verifies I²S1 TX stopped and channel 5 disabled, and checks the codec mute write and readback. The DMA host model also tests refused writes and a channel owned by another peripheral.

The [ELF audit](../../scripts/audit-player-panics.mjs) requires Rust's `llvm-tools` component or an explicit `LLVM_OBJDUMP` executable. It verifies that the linked fault and panic entry points reach the crash entry, fails on direct panic edges reachable from that entry, and flags linked unwinding, abort or C++ throw routines. Its inventory includes bounds and slice checks, RefCell borrow checks, and explicit panic sites. Review remaining foreground sites when the linked inventory changes. The direct-call audit does not resolve indirect targets or prove that an input cannot reach a listed site.

The virtual MP3 C++ kernels use `-Oz` to fit crash telemetry inside the 152 KiB RX window. This favors linked size over kernel throughput. The hardware and host optimization settings stay as before. The linked MP3 fixtures check decoded PCM and modeled playback at the supported fixture rates.


## Crash feature branch results before integration

| Linked profile | RX bytes | Space before the proof page | Direct application panic sites |
| --- | ---: | ---: | ---: |
| Virtual Nano | 155,648 | 1,112 | 62 |
| Private hardware | 196,608 | 34,880 | 60 |

Both linked memory checks and both crash replays passed for each profile. The panic audit found no direct panic edge from either crash entry and counted three indirect call instructions in the functions it reached for each link. All ten linked virtual MP3 tests passed, including the two CRC fixtures and seven encoded-rate cases. These are offline and simulated results.
