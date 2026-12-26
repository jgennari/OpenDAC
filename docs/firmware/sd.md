# SDHC and SDXC sectors

[board/src/sd.rs](../../board/src/sd.rs) implements `crate::fat::BlockDevice` in `no_std`. The [native controller](../../board/src/sd/controller.rs) polls SDMMC0 to read one 512-byte sector per CMD17. SDXC describes the transport. Mounting an SDXC card still requires a supported filesystem.

## Menu integration

1. Supply `sd::Registers` with aligned, ordered, volatile `read32` and `write32` operations and a wrapping, free-running `now_us() -> u32`. The timer must advance inside synchronous calls. An event-loop uptime variable that only advances between calls will fail setup. The caller owns SDMMC0, its clocks and resets, GPIO0.11 and the six SD mux fields. Serialize GPIO0 read-modify-write operations with other GPIO0 users. IRQ delivery to the SD controller stays masked, and GPIO0.11 uses a masked interrupt latch.
2. Construct `Controller::new(regs)` and call `prepare()`. Absence returns `Error::Removed` before accessing SDMMC0. Call `Card::init(&mut host, NATIVE_LIMITS)` for a borrowed card or `OwnedCard::init_owned(host, NATIVE_LIMITS)` for a session that owns its host. Owned initialization returns `(Error, host)` after abort on failure. Both forms implement `BlockDevice`. A successful owned session returns its host through `into_host()`.
3. Drop the mounted filesystem and call `Controller::power_off()` when ending the session or before Loader handoff. For an owned filesystem, recover the card from the filesystem first. Dropping a controller in Rust alone does not release slot power. Failure during initialization or a read aborts and invalidates the card. A fresh mount needs a newly prepared session and fresh FAT and library state.

Preparation samples the active-low GPIO0.11 level after arming a masked rising-edge latch. A high level or latched rising edge permanently invalidates the session, including a remove/reinsert between CPU samples. GPIO0.11 is the sole detect source. This depends on the actual switch, pull and raw interrupt behavior. Very short transitions may fail to reach the synchronizer. The GPIO latch is acknowledged only while establishing a fresh session.

SDMMC0 uses the 24 MHz crystal through CRU CLKSEL7. Bit 7 selects the crystal and bits 4–0 divide by the field plus one. The controller's CLKDIV divides by twice its value for nonzero settings. The `player` build uses CRU divide-by-one and CLKDIV 30 for nominal 400 kHz identification. After CMD13 confirms transfer readiness, CLKDIV 1 gives nominal 12 MHz transfers. Other builds use CRU divide-by-three and CLKDIV 10 or 1 for nominal 400 kHz and 4 MHz. The CRU write mask covers only the SDMMC0 selector and divider fields. No PLL is used.

Clock changes use disable, program and re-enable with three clock-only commands. Identification uses one bit. The hardware player then [negotiates up to four bits](../development/usb-width.md) at 24 MHz with default SD signaling. Preparation pulses SDMMC0 reset and requests 20 ms off and 20 ms on before identification. A failed setup on an enabled controller removes its power request, asserts the controller reset and gates its card clock. Those actions affect the SD controller and do not confirm socket-rail voltage.

The 12 MHz setting reduces the wire time of the 512-byte payload from about 1.02 ms to 0.34 ms. The two physical starvation logs both recorded a 3.108 ms maximum sector read. The offline register model checks the clock protocol. The [12 MHz bench run](player-stop.md#sustained-sd-playback-result) recorded a 2.415 ms maximum and sustained playback to the planned Stop. This measures the whole sector read on one card.

## Protocol and bounds

1. CMD0 requests initialization clocks. CMD8 must echo voltage code 1 and pattern 0xaa. Each power-up attempt requires a successful CMD55 with APP_CMD asserted, then ACMD41 with argument `0x40ff8000`. The ready OCR must indicate high capacity, a common voltage window and no 1.8 V switch.
2. CMD2 requires a long CID other than all zeros or all ones. CMD3 must return a nonzero RCA and no R6 error. CMD9 uses the RCA in bits 31–16. Only CSD structure 1 with READ_BL_LEN 9 and capacity above 2 GiB is accepted.
3. CMD7 selects the card. The idle wait before CMD13 covers the select busy interval. CMD13 must report transfer state and READY_FOR_DATA. R1 errors and locked cards fail closed.
4. An LBA outside `0..sectors()` fails before host access. A valid LBA goes directly into CMD17. The transport stages 128 little-endian words in a 512-byte local buffer and only publishes them after clean DTO and an empty FIFO. Budget that sector alongside output and filesystem buffers.

The controller checks command acceptance independently of command completion. It drains the FIFO by availability even below the receive watermark, preserves data events while acknowledging command done, and checks raw faults ahead of completion. USB File additionally uses [checked CMD24 sector writes](../development/sdwrite.md). The local player remains a read-only FAT client.

The controller limits clock-update/reset waits to 5 ms each, command response to 20 ms, idle/busy waits to 100 ms and the whole CMD17 data phase to 100 ms from command issue. Unready ACMD41 responses get 10 ms spacing and the power-up retry window is about 1.1 s. Setup and Card waits also have iteration ceilings. Initialization issues at most `7 + 2 × attempts` card commands and a sector read makes at most `131 × polls` Card polling calls. These are synchronous bounds and do not guarantee a scheduling deadline for display, Live or audio.

## Hardware verification before deployment

- Confirm GPIO0.11 polarity, pull and masked edge latching on the unit, including rapid remove/reinsert and an empty socket. Check that stock handoff leaves the pin and adjacent interface fields available.
- Measure socket rail ramp and discharge, CLK/CMD/DAT0 idle levels, and actual clock rates and hold timing. The register sequence and nominal delays have only offline evidence. Check Loader recovery after both successful and failed preparation.
- Compare known sectors, including first and last LBAs, across multiple SDHC/SDXC cards before enabling filesystem and playback. Measure read latency, refill headroom and Live responsiveness under OLED, USB and interrupt load. A 100 ms read timeout and roughly one-second identification window can delay a synchronous menu.
- Budget the linked image and the stack high-water mark with the extra sector and the unified filesystem/player state.

## Stock 1.6.0 evidence

Static Thumb inspection of the local slot matching the [recorded SHA-256](../recovery.md) beginning `20e597ab`. M0 starts at file offset `0xf8c` and executes at `0x03050000`. All offsets below are hex relative to M0 unless labeled otherwise. The [prior storage trace](../hardware/audio-hardware.md#from-a-card-to-sectors) records the retail code comparison. Register meanings follow the [RKNanoD TRM](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf), §2.1, chapters 3–4 and chapter 10, especially §10.4.2 and tables 10-2 and 10-3.

| Evidence | Interpretation |
|---|---|
| +1b7dc and +1b7f6, file record 0x249dc | ID high half 4 dispatches through record +4 to +1172e. Setup +7320 calls +1239e with controller 0. That routine selects `0x60020000` at +123de. Controller 1 at `0x60030000` is the separate eMMC interface. |
| +1204a–12072 | CRU +0x30 receives `0x009f009f`. GRF +0x20 and +0x24 receive `0xfc005400` and `0x003f0015`, selecting function 1 on GPIO1.5–.10 for CMD, CLK and D0–D3. Pin selection alone does not establish the active bus width. |
| +117c0 → +11a64 → +9abc | GPIO0.11 is sampled twice. The second low sample reports present. +11a64 tracks changes and query 2 clears the latch. +117d4 invalidates absent media. This is a software detect candidate, with no proof of debounce or detection between samples. |
| +12300–1238a | CTRL reset mask 7, FIFOTH `0x300f0010` (RX watermark 15), CTYPE 0, TMOUT `0xffffff40`, raw status clear, INTMASK `0x283c`, controller 0 callback +1192c and CTRL interrupt enable. +11fd2 maps controller 0 to vector 0x14, consistent with IRQ 4. |
| +738c → +120d2 | +11a30 controls PWREN and calls +114c0 for CRU +0x84 bit 8. +122bc(0,1) selects one bit. +11934 takes 400, consistent with the TRM's 400 kHz identification rate. +119ea updates CLKDIV and +11dc0 updates CLKENA using clock-only command `0x80202000`. Actual rail sequencing and clock rates remain unverified. |

The one-bit setting applies during identification. See the [conditional four-bit switch](../development/usb-width.md#stock-four-bit-path-on-hw-10) after selection.

### Command path

Stock +12152 sends descriptor `0x8100` for CMD0 and +12196 supplies `0x1aa` to CMD8. Stock also probes CMD5. The SD path at +12964 selects `0x41ff8000` or `0x00ff8000`, checks APP_CMD at +129b8, submits ACMD41 at +129ce and caps retries at 0x7f8. The model deliberately clears the voltage-switch request, requires high capacity and uses caller-supplied limits. It skips stock's CMD16 at +12c30 because the supported cards use fixed 512-byte sectors. The explicit CMD13 check is a model choice based on the TRM's data-transfer guidance.

+12a96, +12abc, +12b24 and +12c0a identify CMD2, CMD3, CMD9 and CMD7. +11d5a copies RESP0–3 in ascending order. +12b78 tests the top two bits of RESP3. +12baa combines RESP1's upper half and RESP2's low bits, then scales in 32 bits. The model masks C_SIZE bits 69–48 explicitly and computes `(C_SIZE + 1) × 1024` sectors in u64. The maximum count is 2³² sectors (2 TiB). The final LBA still fits in u32.

+12178 installs the Thumb pointer to +11528. +1172e checks bounds and chooses an address shift of zero or nine from flags masked by 0x84. +11574 passes both lengths as 512 and descriptor `0x2351` for one block. The following observations informed the native host.

| Stock path | Controller behavior the host must account for |
|---|---|
| +11aa8–11b68 | Wait for STATUS +0x48 bit 9 to clear when requested. Check CMD +0x2c bit 31 and FIFO empty (STATUS bit 2). A stale FIFO may require a separate reset. |
| +11b86–11bb2 | BLKSIZ +0x1c, BYTCNT +0x20, CMDARG +0x28, then CMD +0x2c. Stock strips descriptor bit 16 and adds start and hold bits `0xa0000000`. CMD17 becomes `0xa0002351`, with data expected and write clear. Bit 16 in CMD7's `0x12147` triggers a software busy wait at +11cfe. Hold timing depends on clock phase. |
| +11840–1192a | MINTSTS +0x40 bit 5 triggers 16 word reads from `0x60020200`. Bits 2 and 3 signal separate command and data events. Stock acknowledges via RINTSTS +0x44. Command acceptance, command completion and data completion are distinct. |
| +11c56–11d98 and +11e00 | Stock checks raw status, including response timeout and read mask `0xa280`. The tail loop checks FIFO empty and remaining word count. TRM pp. 200 and 208–209 explain why transfer-over can precede FIFO drain. |

The new masked GPIO edge latch follows TRM §19.3 and is independent of stock's software change flag. CRU +0x84 bit 8 and +0x98 bit 11 gate card and AHB clocks, and +0xc4 bit 1 resets SDMMC0. The pin settings and PWREN ordering follow the controller-0 branch; the oscillator divider, continuous clocks and wall-time budgets are implementation choices.

## Reproduce offline

Use the verified retail IMG and Capstone environment from the [board map](../hardware/board-map.md#reproduce-offline). These ranges isolate the SD path and avoid the literal pool at +11c00.

```sh
  0:7320:734e 0:12300:12424 0:1204a:12074 0:9abc:9adc 0:11a64:11aa8 \
  0:120d2:121c8 0:121fe:12208 0:12964:12bba 0:12bf6:12c42
  0:4cac:4d42 0:11450:114f2 0:11962:11a4e 0:11dc0:11e00
  0:1172e:11776 0:11528:115ae 0:11aa8:11bd0 0:11c56:11d9a \
  0:11840:11934 0:11e00:11eac
cargo test --offline --locked -p opendac-board --lib sd::
cargo check --offline --locked -p opendac-board --lib --target thumbv7m-none-eabi
cargo clippy --offline --locked -p opendac-board --lib --tests -- -D warnings
```
