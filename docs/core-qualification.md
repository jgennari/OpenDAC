# NanoD calculation core qualification

The standalone probe stages the existing Core B reset image, releases CAL reset at the inherited 48 MHz clock, and waits for a fresh `CALB` acknowledgment from a core that reads CPU ID 1. It then restores the CAL reset and gate. The probe has no menu or player caller. The [USB Loader register check](cal-handoff.md#usb-loader-result-on-hw-100) passed. Nano execution and SRAM qualification are open. [Probe implementation](../board/src/core_start.rs) · [Reset image](../board/src/decode_core/boot.rs)

## Register and memory evidence

| Item | Local evidence |
| --- | --- |
| CAL HCLK gate | CRU `0x40180080[2]` is active high. TRM §3.7.2 and Fig. 3-2. Stock M0+`214be` passes `(2,1)` to M0+`4cac`, which generates `0x00040000` at the gate register. The clock-off path at +`214b0` passes `(2,0)`, generating `0x00040004`. |
| CAL reset | CRU `0x401800cc[2]` is active high and asserted at chip reset. Stock M0+`214c6` and +`214ee` call M0+`4d1c` with `(0x32,1)` and `(0x32,0)`. The helper uses CRU base literal `0x40180000` at M0+`4dd0`, selects reset register 3 and emits `0x00040004` and `0x00040000`. It then invokes the short delay with argument 5, scaled from cached core Hz. |
| Power and fabric | PMU `0x5002000c[1]` requests PD_HIGH down and `0x50020010[1]` reports that state. Stock M0+`2183a` confirms the request address and bit. M0+`21664` onward contains a wider power-up, clock and reset path. The first probe admits only an already-powered domain with the relevant HIGHRAM, SYSRAM and bridge clocks available. [TRM §5.4.2](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=105) |
| Reset-vector alias | TRM Fig. 2-1 shows CAL address zero aliasing HIGHRAM0 at `0x01000000`. In the verified stock slot, M73–M82 load code there. For M73, slot bytes at `0xb8904` begin with MSP `0x01022000` and Thumb PC `0x0000298d`. The Thumb startup disassembles at aliased offset `0x298c`. M79's corresponding vector is `0x0000567d`. Core B's absolute SYSRAM windows also appear in Fig. 2-1. [TRM memory map](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=17) |
| Identity and status | GRF CPU ID at `0x500100fc` distinguishes Core A (0) and Core B (1). Stock M0+`517e` reads that address. CAL status at `0x500100e4` exposes lockup and halted in bits 2–3. The probe uses the ID from the executing core and the CAL status from A. [TRM §§4.3 and 4.6](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=100) |

Stock M0's launch path clears `0x03004560`, releases CAL reset and polls that word with a bound. The stock mailbox handler at M0+`21516` sets that word for the relevant reply. The new probe uses an independent coherent SRAM marker. Nanite's mailbox and clock patches corroborate the core split and the stock decoder's use of Core B. The probe uses the saved Loader clock tuple and avoids an APLL or PMU transition. [Installed slot provenance](image.md#read-only-installed-reference) · [Loader clock capture](playback-clocks.md#register-path)

## Standalone integration

1. Make a read-only `capture_hardware` snapshot on Core A before taking over clocks or touching HIGHRAM. Record the raw fields and the `Handoff::validate` result separately for USB Loader reset and battery cold boot. The existing DMA snapshot lacks CAL gate/reset, PD_HIGH status and CAL GRF status. [Saved DMA handoff](dma-audit.md#usb-loader-handoff)
2. Reserve HIGHRAM0 `[0x01000000, 0x01001000)` for the boot image and a 2 KiB descending stack. Reserve the SYSRAM0 marker line `[0x03007fe0, 0x03008000)` against every scratch user. The latter is inside the existing CPU-tested scratch range and still needs exclusive ownership and cross-core visibility. Keep the Thumb shim, faults and probe code resident in verified SYSRAM1 RX. Add linker reservations and verify the resulting ELF against the Loader and all other allocations before running. [Native scratch evidence](dma-audit.md#scratch-visibility-and-timing)
3. Qualify bounded access to the power/clock registers and both SRAM windows. With CAL reset held, verify reachability and preservation of guards around the proposed SRAM spans. Verify the actual barriers and timebase, including a delay of at least 5 µs after reset writes and before remasking the clock. Call the opt-in ARM `run_hardware_probe(rx, timeout_ticks, max_polls, ticks, settle)` from the standalone diagnostic with audio and DMA idle. `run_probe` accepts a separate backend for offline replay.
4. A passing report pairs `Ready` with `Restored`. The Cortex-M3 shim masks interrupts, validates CPU ID 1 and publishes the marker with release ordering. The A-side verifies the cleared marker before release, polls with an acquire load, and enforces both a tick deadline and a poll cap. Capture the report, CAL state and guards across repeat launches and an intentional missing-ack trial. The software timeout covers polling once register access returns. Any unconfirmed cleanup leaves the allocations reserved. Confirm CAL reset actually halts execution and leaves the bus idle before reassigning those ranges.

The outstanding evidence is the actual CAL/PD_HIGH handoff from battery boot, exclusive ownership of the HIGHRAM0 reset page and scratch marker, and successful cross-core instruction fetch, SRAM publication and reset quiescence on the Nano. The first trial will refuse a running Core B, a powered-down or gated fabric, or an unrecognized clock profile. After the handshake, qualify the decoder mailbox separately, including the atomics, backpressure and SRAM visibility under load. The real 88.2 and 96 kHz stereo files are both 24-bit. They are playback qualification inputs for the worker, DMA and native clock path after the non-audio proof.

## Offline checks

```sh
export CARGO_TARGET_DIR=target/exp-core-qualification
cargo test --offline --locked -p echolab-board --lib core_start::
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```

The register model asserts the exact masked writes, preserves neighboring fields, rejects unavailable or inherited active resources, checks SRAM readback before release, and exercises stale markers, deadline wraparound, a stalled timer, unexpected replies, lockup and reset cleanup failure. No hardware or flash operations were performed.

To reproduce the stock evidence, use the digest-checked local slot and Capstone from the existing board research environment.

```sh
PYTHONPATH=target/ref:board/research target/board-venv/bin/python - <<'PY'
from pathlib import Path
from capstone import CS_ARCH_ARM, CS_MODE_MCLASS, CS_MODE_THUMB, Cs
from board_map import file_offset, module, word
from trace_startup import read_slot

backup = Path("target/usb/backup-path").read_text().strip()
slot = read_slot(Path(backup) / "slot-0.bin")
thumb = Cs(CS_ARCH_ARM, CS_MODE_THUMB | CS_MODE_MCLASS)
for start, end in ((0x4cac, 0x4d44), (0x21494, 0x2153c), (0x2183a, 0x2184e)):
    for insn in thumb.disasm(slot[0xf8c + start:0xf8c + end], 0x03050000 + start):
        print(hex(insn.address), insn.mnemonic, insn.op_str)
for index in range(73, 83):
    load, address, *_ = module(slot, index)
    offset = file_offset(slot, load)
    print(index, hex(address), hex(word(slot, offset)), hex(word(slot, offset + 4)))
PY
```
