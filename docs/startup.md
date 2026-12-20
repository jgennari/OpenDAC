# EchoLab hello startup · Echo Nano HW 1.0.0 / SW 1.6.0

> This record describes the retired Hello startup fixture. [Active builds](build-map.md)

This is an **offline handoff experiment**. The hello binary (historical source: `../board/src/bin/hello.rs`)
starts on one emulated Cortex-M3 and attempts one display update. The linked
image contains EchoLab code and Rust runtime support. It has no dependency on
stock routines, a firmware dump, a USB device or a loader service.

## Run the check

Use the [board prerequisites](../board/README.md) including the Rust
`thumbv7m-none-eabi` target, pyelftools 0.32 and Unicorn 2.1.4. From the repository root

```sh
PYTHON=target/board-venv/bin/python ./board/hello/check.sh
```

The script (historical source: `../board/hello/check.sh`) builds a host reference and the release ELF.
Add `--trace` to print every MMIO store in execution order for each run. To
check an existing unstripped ELF independently, run

```sh
expected=$(cargo run --locked --quiet --release -p echolab-board --bin hello)
target/board-venv/bin/python -B board/hello/verify.py \
  target/thumbv7m-none-eabi/release/hello "$expected"
```

## Entry and termination

The [linker script](../board/hello.ld) reserves a descending 4 KiB stack at
`0x03003000..0x03004000` and up to 16 KiB at `0x03050000` for one RX load
segment. The stack has no load segment. The linker rejects nonempty data or BSS.
The first two words give the initial MSP and Thumb Reset pointer. The 1 KiB
table covers all 16 core slots and room for 240 external IRQs. Reserved core
slots 7–10 and 13 are zero. All handlers except Reset share a stack-free trap.

The assumed handoff is privileged Thread mode, Thumb state, with a usable MSP.
Reset first executes `cpsid i`, reloads MSP from the table, selects MSP via
CONTROL, writes VTOR and synchronizes before entering Rust. PRIMASK stays set.
NMI and HardFault can still occur. An exception before vector installation or
with an invalid stack is outside the model.

Rust calls `show_with` once with `Framebuffer::hello()` and a volatile 32-bit
register adapter. Success returns to the `idle` spin loop. Failure, panic and
unexpected vectors converge on `fault`, which masks interrupts and spins at a
different address. Neither loop retries, returns to a caller or services a
watchdog.

## What Unicorn checks

The [verifier](../board/hello/verify.py) validates the ELF layout, Arm attributes,
entry and every vector. It loads the RX bytes and maps only the stack and the
pages containing the following registers. Hooks restrict data accesses on those
pages to the listed words and check PRIMASK at each access.

| Address | Assumed behavior |
| --- | --- |
| `0xe000ed08` | First store sets VTOR to `0x03050000`. The hook checks the store only. |
| `0x5001000c` | Upper-half write mask selects low bits 3:0 for GPIO function zero. Other fields retain their initial values. |
| `0x40160000` | GPIO0 latch readback. Preload SDA and SCL low with both released. |
| `0x40160004` | GPIO0 direction readback. Only bits 24 and 25 may change in either GPIO word. |
| `0x40160050` | Read-only external input. Ideal pull-ups and an optional acknowledgement on SDA. |

The [board map](board-map.md) motivates GPIO0.24 as SDA and GPIO0.25 as SCL.
The model begins with mixed register values and an alternate mux function.
It decodes START, clock edges, ninth-bit release and STOP from the actual
stores. It checks line release, the final SP and PRIMASK, and execution in the
expected loop within a five-million-instruction budget.

- **ACK** yields 43 transactions and 637 acknowledged bytes. The verifier
  checks address `0x78`, control bytes, the [OLED](oled.md) Pages0To3
  configuration at Level2, page selection and all four 128-byte payloads.
  The host packs the same renderer's pixels independently of the OLED driver.
  This comparison tests the transport and target output. A rendering error
  shared by both builds could still pass.
- **NACK** on the first address yields only `0x78`, a STOP and the fault loop.

## Limits

The emulator assumes exclusive use of clocked GPIO, a powered and reset-ready
panel, instantaneous transitions and a plausible profile. It does not simulate
electrical behavior, display contents, delay calibration, exception delivery,
other cores, RAM ownership, loader behavior or watchdogs. No power hold, panel
rail or wheel/reset pin is driven. The addresses follow the [offline
measurements](standalone.md#direct-comparison-of-nano-releases). Actual boot,
visible pixels and [recovery after an early failure](recovery.md) remain
unverified.
