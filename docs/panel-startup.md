# OLED startup in Echo Nano 1.6.0

**The stock code identifies the bus and configuration sequence. It does not establish which net powers or resets the glass.** Keep [show_with](../board/src/panel_bus.rs) limited to GPIO0.24/.25. Its caller still needs a powered, reset-ready controller in page mode. Stock wake alone cannot establish that condition at loader handoff.

## Cold start

These are static observations on the normal return path. Offsets are hexadecimal within each module. See the [board map](board-map.md#display-dispatch-and-pin-ownership) for the display callback table and GPIO helpers.

The [reference loader replay](loader-compat.md) enters the installed application at M0+8940 through the data vectors. Static inspection of M0+8940–89b4 shows a call to the clearing loop at M0+131b0, then VTOR set to `0x03050000`. The stub reloads SP and the branch pointer from that code table and branches through `0x030661a7` to M0+161a6. EchoLab goes directly to its own code vectors.

1. M0+16224 calls +5700 → +9b2e (`cpsid i`). M0+1622c then calls M1+cb6. M1+d16–d18 writes `0xffff4000` to `0x4018009c`, clearing bit 15 in the low half under the high-half mask. M1+d7e → M0+95c4 → +9b2a executes `cpsie i` **before** M0+1624a calls M1+e02. The early interrupt mask cannot be assumed to protect display init.
2. M1+e04 calls M0+51c0. GPIO2.6 goes high (+5236), GPIO2.4 low (+539e), GPIO2.15 high (+5462). Each uses mux function zero, output direction and a latch write. GPIO2.6 also participates in [shutdown](board-map.md#power-click-and-side-controls). It is a poor candidate for a panel-only control.
3. M1+e1c calls M1+a98. At +b26–b90 it changes .14 and .15 to inputs, samples them, installs the wheel handler and configures timer 0. At +b7e the argument 0x23 to M0+9634 selects bit 19 at `0xe000e100` (NVIC interrupt enable). The handler M0+160b0 → +131dc sets .15 to input again at +13202.
4. M1+e5a calls M1+1200. At +1208, M0+4d1c(13, 0) writes `0x20000000` to `0x401800c0` and calls the delay at M0+19214 with 5. This is a masked register operation distinct from a GPIO pulse. M1+1240 calls +1138, which selects the display record. M1+11f6–11f8 calls its +4 entry, M4+6c8. No GPIO2.4 high write appears in this callback or the dispatch sequence.
5. M4+6d0 selects .15 and +6da makes it output **once**. Calls at +6e4, +6f4 and +704 write high, low, high. Each is followed by M0+19238 with argument 10, 50 and 10 respectively. The countdown starts at the 32-bit product of the argument and `floor(word[0x03007cd8] / 3000)`. These are uncalibrated counts. A timer interrupt could change direction during a wait. M0+8fc2 writes only the latch, so subsequent writes would leave the pad as input. Interrupt delivery and actual levels remain unknown.
6. M4+70e–742 sends `78 00 a0`, then reads with `79` and saves the byte at `0x0300d13b`. The profile comparison at +744 uses `0x0300d3b6` instead. For the nonzero branch, +750–7f6 sends the [configuration](oled.md#driver-contract) through `8d 14 af`. M1+e88 later returns to M1+a98 for input setup.

## Why wake differs

M0+18bca calls M4+24a to send `ae ad 8b`, drives GPIO2.4 low, then calls M0+4cac(0x7f, 0). M0+18bfc drives .4 high, calls M0+4cac(0x7f, 1), then dispatches M4+266. The helper sets bit 15 at `0x4018009c` on standby and clears it on wake, followed by M0+9578(5). The cold-start write at M1+d18 already selects the wake value for this bit. The [Rockchip TRM pp. 44–48](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=44) identifies this bit as the internal LCD controller clock gate. The cold-start write at `0x401800c0` clears bit 13, releasing the internal LCD controller from software reset. GPIO0 has separate clock and reset controls (pp. 47 and 51). Neither LCD controller write establishes the external OLED supply voltage or reset level. EchoLab uses GPIO0 for software I²C and leaves the LCD controller alone.

The nonzero wake branch repeats the same 27 commands without the .15 pulse or ID read. Both branches of the power-state transition also touch the shared register above. Copying the .4 high write alone from wake would assume both its role and its required initial state. The traced calls cannot exclude indirect writes elsewhere or establish board wiring.

## Reproduce offline

Use the local extracted retail IMG and Python with Capstone as in the [board-map checks](board-map.md#reproduce-offline). The reader checks SHA-256 `a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730` and reports the init, standby and wake callbacks. Each range ends just before the final offset.

```sh
python3 -B board/research/board_map.py "$IMG" \
  0:16224:16252 0:5700:5704 0:95c4:95c8 0:9b2a:9b32 1:d16:d1a 1:d7a:d82 1:e02:e8c \
  0:521c:523a 0:5384:53a2 0:5448:5466 1:b26:b90 0:9634:9678 0:160b0:160c0 0:131dc:13218 \
  1:1200:1248 1:1138:1200 0:4d1c:4d44 0:19214:1924c 0:8f88:8fe2 4:6c8:8c6 \
  0:18bca:18c2e 0:4cac:4d1c 0:9578:9580 4:24a:31e
cargo test --offline --locked -p echolab-board --lib panel_bus
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```

The tests cover command order, failed transfers and the GPIO0 register boundary. They cannot establish power, reset, pull-ups or visible output. Resolving those requires a schematic or independent passive traces of cold start and wake aligned with the actual panel supply, reset, wheel and bus signals. Any future board sequence needs separate verification of register ownership and timing, plus corresponding changes to the [Thumb verifier](../board/hello/verify.py) before integration.
