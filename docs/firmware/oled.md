# Echo Nano OLED · offline driver

For the owner's HW 1.0.0 / SW 1.6.0, the strongest evidence is **software I²C at seven-bit address `0x3c`, SDA on GPIO0.24 and SCL on GPIO0.25**. This describes stock code. The exact controller, electrical wiring and active display mapping on the unit remain unverified. No device was accessed.

[FiiO's specifications](https://www.fiio.com/ECHONANO_parameters) name the RK NanoD and 0.91-inch OLED. The I²C framing, page commands and `8d 14` sequence fit the [Solomon Systech SSD1306 reference, §§8.1.5, 10.1 and charge pump appendix](https://cdn-shop.adafruit.com/datasheets/SSD1306.pdf). Compatible controllers share commands. Neither the specifications nor the firmware checks below establish a part number. A panel marking, board BOM or documented, discriminating ID would help resolve it.

## Trace the evidence

Use the [1.6.0 retail image](https://fiio-firmware.oss-us-west-1.aliyuncs.com/ECHO%20NANO/ECHO%20NANO%20V1.6.0.zip) from [FiiO's release thread](https://forum.fiio.com/note/showNoteContent.do?id=202605161533005115232). The local NANOV160.IMG matched the [SHA-256 and module reader](../history/standalone.md#direct-comparison-of-nano-releases). Decode little-endian Cortex-M Thumb instructions at the execution addresses below. Module 0 starts at file offset `0x0f8c` and executes at `0x03050000`. Module 4 starts at `0x2d3dc` and executes at `0x03078a80`. The table uses offsets relative to each module's code start.

| Module + offset (hex) | Observation |
|---|---|
| 0 + 8f88, 8fc2, 8fe2 | Direction, output and input helpers use bank table +22f68 and register offsets 4, 0 and 0x50. Bank 0 is 0x40160000 and bank 2 is 0x50030000, matching [RK NanoD TRM §19.3.4](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321). |
| 0 + 182ba, 1833a, 18484, 184d2 | Start, MSB-first byte, data and command routines. GPIO0.24 falls with GPIO0.25 high, then changes with the outgoing bit while .25 clocks it. A ninth clock follows. Writes use 0x78 then control 0x40 for data or 0x00 for one command byte. The writer doesn't sample ACK. |
| 4 + 6c8, 70e, 73e | GPIO2.15 pulses high–low–high with delays. Stock sends command 0xa0, reads a byte via 0x79 and stores it at 0x0300d13b. Module 9 +21c logs it with an LCD_ID_show string and compares it with 0xff. This gives no unique controller ID. |
| 4 + 744 through 8c4 | The configuration branch reads a **different** byte at 0x0300d164 + 0x252. Module 32 +1abe can change this flag and call 0x03068bfc. The flag is mutable. No profile is inferred from HW version or the ID read. |
| 0 + 18628, 1850e | Pixel mask is 1 shifted by (y & 7). The writer selects high column 0x10, low column 0x00 and page 0xb0 + bias + (y >> 3). It sends column 0 then 1 through 127. Module 0 +17daa and +17e1e branch here. |

**Pin conflict.** GPIO2.15 also appears in the wheel input path. Treat the pulse as a reset candidate only. The standby and wake paths at module 0 +18bca and +18bfc also change GPIO2.4. Pin sharing, mux state, power sequencing, delays, pull-ups and clock rate require independent evidence before implementing any physical transport. The driver leaves all GPIO untouched.

## Driver contract

[board/src/oled.rs](../../board/src/oled.rs) takes a caller-supplied `Transport`. Choose a `StockProfile` explicitly for both operations. There is no default. Values in this table are hexadecimal.

| Profile | Flag | Segment / COM | Mux / offset | Contrast at levels 0–4 | Pages |
|---|---|---|---|---|---|
| Pages0To3 | nonzero | A1 / C8 | 1F / 10 | 05 15 25 35 45 | B0–B3 |
| Pages2To5 | zero | A0 / C0 | 3F / 00 | 0A 24 61 F5 FF | B2–B5 |

- `configure_after_reset` models only the 27 configuration bytes following the pulse and read. Each goes in its own command write, including arguments. This includes charge pump and display enable. It assumes the matching reset state and omits all board startup and probing.
- `flush` assumes that profile is active in page mode. It converts the shared 128×32 `Framebuffer` via `pixel`, top row in bit 0, using one 129-byte buffer. Four pages each take three command writes and one data write. Transport errors stop the operation immediately. Configuration failures leave the panel state unknown.
- Each call models a logical addressed write. A transport may finish each with STOP. Stock can start the next command directly after page data and explicitly stops after the final page. The mock checks bytes and ordering, without reproducing electrical timing.

The implementation follows module 0 +1850e for rows 0–31. Other paths differ. Module 0 +144b4 sends column zero before a loop starting at zero, yielding 129 pixel bytes. Module 4 +560 starts at column two. Some routines allow five pages. Which path is visible at any particular point in stock operation remains open. The tests verify the chosen four-page mapping, without claiming glass alignment.

## Offline checks

```sh
cargo test --offline --locked -p opendac-board --lib oled
cargo check --offline --locked -p opendac-board --lib --target thumbv7m-none-eabi
```
