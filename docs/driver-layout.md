# Stock audio driver placement on Echo Nano 1.6.0

The current menu and stock audio code cannot coexist at their existing addresses. The entire menu load lands inside resident stock M0 code, including the codec startup and teardown, GPIO mux helpers, and I²C1 IRQ handler. Absolute Thumb calls into the stock driver with this layout would enter overwritten memory. Here M0 means module 0 of the slot, which runs on a Cortex-M3.

## Reproduce offline

From the repository root, use the saved stock slot and the board Python environment with Capstone and pyelftools.

```sh
slot="$(cat target/usb/backup-path)/slot-0.bin"
PYTHONPATH=target/ref target/board-venv/bin/python -B \
  board/research/driver_layout.py "$slot" target/deploy/menu.elf
```

The command prints half-open ranges, returns 1 for a modeled stock collision, 0 for a layout with no modeled collision, and 2 for invalid inputs. It verifies the slot's full SHA-256, checks selected branch instructions and literal values, and reads the ELF's load segments and initial stack pointer. The 4 KiB stack depth comes from the [menu linker script](../board/hello.ld). The checker covers the in-memory size of every load segment, including a possible zero-fill tail, and separately checks distinct physical destinations for file-backed bytes. Stock coverage is the union of every nonempty destination in the 91 slot descriptors, including alternate overlays. The command emits a text report.

| Input or range | Observed value |
|---|---|
| Slot SHA-256 | `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45` |
| Menu ELF SHA-256 | `366f937b173225f565010394f8f995851c7042d8256042ea2d40c056ee29738e` |
| Menu RX, including vectors | `[0x03050000, 0x03056e68)`, 28,264 bytes, Thumb Reset `0x03050401` |
| Menu stack | `[0x03003000, 0x03004000)`. Stock M0 data vectors also give initial SP `0x03004000`. The stock stack depth is unknown. |
| Stock M0 code | `[0x03050000, 0x030766e4)`, source offset `0xf8c` |
| Stock M0 data and BSS | `[0x03004000, 0x03005d6c)` and `[0x03005d6c, 0x0300e6b8)` |
| Stock M11 code | `[0x0307a64c, 0x0307b188)` |
| Stock M33 code | `[0x03080440, 0x03084938)` |
| Stock M33 data and BSS | `[0x03022fc8, 0x03035500)` and `[0x03035500, 0x03039fc4)` |

## Audio dependencies that affect placement

| Path | Evidence from the pinned slot | Result with the current menu |
|---|---|---|
| Start and stop | M11+6ea and M33+23dc call the startup wrapper at `0x03054162`. Its main configuration routine is `0x03053e86`. The M33 exit callback calls `0x03053e5e` when its guards allow teardown. The shared register literals include `0x030540e8`. | The menu overwrites all three entries and the literal pool. |
| GPIO and clock | M0+4df8 (`0x03054df8`) selects mux functions. M0+8f88 and +8fc2 (`0x03058f88`, `0x03058fc2`) set direction and latch using the base table at `0x03072f68`. Its bank 1 and bank 2 entries point to `0x40170000` and `0x50030000`. Delay routines near `0x03069214` use cached Hz at `0x03007cd8`. | Mux and clock setup overlap. Direction, latch, delays and their state are outside the menu's load. |
| DAC I²C | Stock registers are accessed through M0+15518/+155d6. Transport opens at +1c56c, closes at +1c794 and sends/receives at +1c97c/+1cc28. The I²C1 controller table word at `0x0307378c` points to `0x40050000`. Open sets stock vector `0x2e` to Thumb `0x0305645f`. Its handler updates the completion flag used by the transport poll loops. | The low-level transfer helpers and IRQ handler overlap even though the wrappers and open/close/TX/RX code sit above the menu. |
| Runtime state and overlays | M0 settings, DAC state, clock cache, vector table and I²C state occupy M0 data/BSS. M33 exit relies on the init byte at `0x0300d0cc`, stream guard at `0x0300d85c`, and the callback record at `0x0302315c`. The initialized record's +0x10 Thumb pointer is `0x030833c1`. M0's USB exit walks the registered callbacks. | The named state and overlay ranges miss the menu image. M60 reuses M33's data base, so a static address alone cannot identify which overlay state is live. |

I²C1's interrupt dependency survives any code-only relocation analysis. Menu Reset switches VTOR to its own vectors, points external IRQs at a fault loop, and keeps PRIMASK set. Stock open installs a handler in the table at `0x03004000`. Keeping stock transport requires a compatible vector and interrupt policy or a replacement transport. Preserve the DAC wrapper's state at `0x0300426c`, the settings bytes around `0x0300d3a8`, I²C state near `0x0300e264`, and the initialized clock and watchdog context. [Stock startup replay](stock-trace.md) · [GPIO and callback evidence](stock-rails.md) · [I²C transport](audio-hardware.md#from-an-audio-overlay-to-the-dac)

## Linking options

1. **Keep stock at its linked addresses and move the menu.** The descriptor gap `[0x030467f8, 0x03050000)` starts after M36 initialized data. For this build, a 1 KiB-aligned RX origin at `0x03048800` ends at `0x0304f668` and clears every stock descriptor. The checker reports that this candidate covers the entire decoded NandBoot2 sample body at `[0x0304a000, 0x0304e494)`. The two fragments on either side of that body are each smaller than this menu. The sample range comes from prior loader analysis. A post-handoff stage would require ownership of that RAM after the loader has relinquished it, or a smaller menu and separately verified memory reservations. Relink the menu for the new origin and reserve a separate stack or explicitly share one stack across synchronous calls. The current `board/image/nano.py` requires a single RX segment at `0x03050000`; the current menu Reset is a standalone entry. [Linker script](../board/hello.ld) · [Slot format](image.md) · [Loader relocation](loader-compat.md#measured-handoff)
2. **Keep audited stock code at fixed addresses in a hybrid experiment.** Reserve verified stock regions with explicit linker address and overlap assertions. Small Thumb ABI shims can call fixed entries using the Thumb bit. Keep the dependent code and pools plus initialized data, zero-fill, vectors and services at the expected addresses. If only selected spans are retained, trace all branch targets and computed dispatches, including error paths, before reclaiming any M0 space. The current menu would need to be relinked around the reserved spans. A smaller interface substitutes EchoLab's transport and timing/GPIO services and defines the state supplied to the stock register sequence. That trades the IRQ and hardware ownership dependencies for a shim and equivalence work.
3. **Move stock code only with explicit relocation or reimplementation.** Moving an entire block together preserves internal relative displacements when alignment and layout are preserved, but absolute pointers such as `0x0305645f` still require changes. Extracted functions can lose PC-relative literals, `adr` references, table branches and calls to other stock code. Audit literal pools, vector entries, Thumb-tagged pointers, indirect callbacks, initialized module state and any cross-block calls. Moving M0 also requires reconciling references in overlays. A native implementation of the stock register sequence with explicit dependencies avoids binary relocation if behavioral reuse is sufficient. [Codec register transcript](codec.md) · [Board codec code](../board/src/codec.rs)

The report checks address intersections and selected static evidence. It cannot establish live RAM ownership, maximum stack depth, installed loader identity, boot or handoff behavior, interrupt delivery, DMA activity, or electrical and analog behavior. A gap in the stock descriptor union can still contain live firmware allocations or loader workspace. The selected audio spans are an inventory of known dependencies, with conservative boundaries, and a full stock placement check remains stricter. All work here used the saved slot and menu ELF offline.
