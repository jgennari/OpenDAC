# Echo Nano panel bus · HW 1.0.0 / SW 1.6.0

[show_with](../../board/src/panel_bus.rs) sends one 128 × 32 frame over GPIO0. It assumes an already powered, reset-ready controller in page addressing mode, live GPIO and mux clocks, working pull-ups on both lines and exclusive bus access. The caller must exclude other writers to the shared GPIO0 registers during read-modify-write.

The [OLED driver](../firmware/oled.md) sends the stock **Pages0To3** fallback with **Level2** contrast (`0x25`), including internal charge pump and display enable commands. Level2 is an experiment choice. The [saved profile](board-map.md#which-oled-profile) and brightness on the player are unknown. The other profile uses different scan directions and pages 2–5. A successful transfer can still leave the glass blank, shifted or reversed.

There is no GPIO2 access, ID probe, reset pulse, board power sequencing, audio setup or pull configuration. The [cold-start and wake trace](panel-startup.md) shows why. The wheel interrupt can change GPIO2.15 to input during the startup pulse. Wake raises GPIO2.4 and changes a shared register before sending the same nonzero-profile commands. Neither sequence establishes readiness at loader handoff. See the [recovery limits](../recovery.md).

## Installed evidence

The verified slot-0 backup used here has 11,534,336 bytes and SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. Its M0 and M4 code ranges match the [identified 1.6.0 retail IMG](../recovery.md#offline-verification) byte for byte. The whole files differ. Offsets below are hexadecimal and relative to each module's code start. M0 starts at file offset `0xf8c` (length `0x266e4`), M4 at `0x2d3dc` (length `0x968`). Decode as little-endian Thumb at `0x03050000` and `0x03078a80`, respectively.

| Word | Access in EchoLab | Evidence in slot 0 |
|---|---|---|
| `0x5001000c` | Write `0x000f0000` once to select function zero on D0 and D1. Upper bits enable only fields 3:0. | M0+4df8 computes the masked register write. M0+182ba and M4+18 separately select bank 0 bit 25 then 24. |
| `0x40160000` | Clear only bits 24 and 25 of the output latch. | M0+22f68 gives bank 0 base. M0+8fc2 updates one latch bit. |
| `0x40160004` | Set direction bit to drive low, clear to release. SDA is bit 24, SCL bit 25. | M0+8f88 selects output with 1. M0+1833a clocks each data bit on .25. |
| `0x40160050` | Read external levels for idle, clock and ACK checks. | M0+8fe2 reads inputs. M4+10a switches SDA to input for a read. |

## Waveform and timing

Stock M0+182ba establishes high levels, lowers SDA, then lowers SCL. M0+1833a writes eight bits MSB first and drives SDA high for clock nine without sampling ACK. M0+18316 raises SCL before releasing SDA high for STOP. At M0+182fa the START routine calls M4+2 with argument 1, running two passes of eleven increments before SDA falls. The bit loop has GPIO helper calls with no explicit delay. M4+18 also omits the START wait.

EchoLab first releases both pads, preloads low and selects GPIO. It emulates open drain using direction changes so the panel can pull SDA low for ACK without opposing a high output. The implementation uses 22 loop iterations after mux selection and each direction write. This reuses the observed count for spacing. Compiler output, processor clock, MMIO latency and rise times determine the actual waveform. No bus frequency has been measured or guaranteed.

Each addressed write has its own START and STOP, including page data. Address `0x3c` becomes `0x78` on the wire. A frame takes 27 configuration writes, 12 page and column commands and four data writes. There are 637 bytes including addresses and control bytes.

`true` means all sampled clocks rose, all bytes received a low ACK and idle checks passed. A busy bus prevents START. After a failed byte the transport attempts STOP, releases both pins and returns `false`. It leaves the mux set to GPIO and latches low. There is no clock-stretch wait, arbitration, retry or bus recovery. Failed transfers may leave partial configuration or pixels.

## Offline checks

```sh
cargo test --offline --locked -p echolab-board --lib panel_bus
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```

The mock decodes direction changes, checks START, ninth-clock release and STOP, compares all 4,096 pixels and rejects unexpected register accesses or changes to unrelated bits. It checks all 27 configuration writes, busy lines, NACKs at each of the 81 configuration byte positions and two page-data failures. These are register simulations only.
