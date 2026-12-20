# Echo Nano DAC control bus · HW 1.0 / stock SW 1.6.0

Stock selects **I²C1C on GPIO2.13/SCL and GPIO2.12/SDA**, at **7-bit address `0x33`**. EchoLab [read the CS43131 ID](#three-byte-identification) over these pins using software I²C after the brief GPIO sequence. The SCL rate, electrical roles of the control pins and analog output state remain unverified.

## Pinmux and clocks

All code offsets are hexadecimal and relative to M0. At +155fc–15604, the read helper calls +1c56c with selector 5, write address byte `0x66` and rate argument 400. The +1c582 jump table (byte 5 is `0x47`) sends selector 5 to +1c610. The controller index is 1, and the table at `0x03073788` contains `0x40040000, 0x40050000, 0x40060000`.

| Function | Register and stock evidence |
|---|---|
| Route I²C1C | `GRF_IOMUX_CON` at `0x500100bc`, bits [3:2] = 2. +1c612 calls +4f12(2), whose +4f3a–4f46 reads the word and ORs `0x000c0008`. That reaches route C from the reset field 0 and preserves C if already selected. An inherited route B (field 1) would become the reserved field 3. A field-only write of `0x000c0008` explicitly selects C. |
| Select pads | `GRF_GPIO2B_IOMUX` at `0x50010044`. +1c616–1c626 calls +4df8 for GPIO2.13/B5 then GPIO2.12/B4, both function 3. The masked writes are `0x0c000c00` for SCL [11:10] and `0x03000300` for SDA [9:8]. These pads also have UART0A and JTAG alternatives. This setup path writes no pull configuration. |
| Open APB gate | +1c6a6–1c6aa calls +4cac(`0x84`, 1). This writes `0x00100000` to `CRU_CLKGATE8_CON` at `0x401800a0`, clearing bit 4 to enable `pclk_i2c1`. TRM Fig. 3-4 shows it fed by `pclk_logic_pre`. |
| Pulse I²C1 reset | +1c6ae–1c6c0 uses +4d1c with index `0x1b`, yielding `0x08000800` then `0x08000000` at `CRU_SOFTRST1_CON` (`0x401800c4`, bit 11), with +19238(1) between them. This resets the SoC controller. |
| Close | +1c86a–1c892 selects function 0 and sets both pads to input. +1c916–1c926 reasserts the controller reset and gates PCLK. +1c96c–1c97a tears down vector `0x2e`. The pads can appear as GPIO inputs between codec accesses. |

+1c6fe calls +4c94, which loads the cached APB frequency in Hz from `[0x03007cc0 + 0x2c]`. +460a–4638 shows the cache update alongside a masked write to `CRU_CLKSEL1_CON` (`0x40180018`, bits [9:8] select ÷1/2/4/8). It derives the cache from the stock system clock value at +0x18 of the same RAM structure. The transfer path does not set the parent clock or APB divider. It computes `n = max(0, ceil(floor(PCLK_Hz / 1000) / (8 * 400)) - 2)` and writes `I2C_CLKDIV` at `0x40050004` with low half `floor(n/2)` and high half `ceil(n/2)` (+1c702–1c740). TRM §22.3.2 gives `SCL = PCLK / (8 * (DIVL + DIVH + 2))`. For example, 24 MHz PCLK would produce `0x00030003` and 375 kHz. The [USB handoff snapshot](audio-hardware.md#usb-handoff-on-hw-100) indicates nominal 24 MHz PCLK. Stock may reconfigure it. This is the I²C control clock. The separate [I²S path and codec clock configuration](codec.md#what-the-registers-establish) supply playback timing.

## One-byte stock read

1. **Send the register selector and STOP.** +155d6–15614 builds `[reg >> 16, reg >> 8, reg, 01]` as four truncated bytes and passes them to +1c97c. +1c9ba requests START (`CON |= 0x09`). +1ca08 → +636c → +60d4 uses TX-only mode (`CON = 1`), packs `66 reg_hi reg_mid reg_lo 01` into the TX FIFO (low byte first), and writes `MTXCNT = 5`. After successful TX, +1cbc8–1cbd8 requests **STOP** (`CON = 0x11`), waits for completion, then writes `CON = 0` at +1cbf8. The selector contains no codec data byte.
2. **Start a separate receive operation.** +15622 invokes +1cc28 with count 1. +1cc50 requests a fresh START, and +1cc92 changes `66` to `67`. +1cc9c → +63e2 → +6198 sets `CON[2:1] = 01` and writes `MRXADDR = 0x01000067` (one valid address byte, +61e0–61f8). The caller's stack argument 3 skips `MRXRADDR` at +61fa–621c, leaving its reset value zero after the controller reset. +623a–6244 sets the final-byte NACK bit and writes `MRXCNT = 1`. +6266–6294 polls RX completion and copies the low byte of `RXDATA0`. +1cdbc–1cdcc requests STOP again, then the success path disables the controller at +1cdea.
3. **Distinguish the two START boundaries.** TRM §22.3.2 describes mode 01 as an address-write phase followed by an internal repeated START and an address-read phase. If that behavior applies with zero valid register bytes, the expected second frame is `S 66 Sr 67 <data> N P` (slave ACKs omitted). The exact second-frame waveform with empty `MRXRADDR` remains unobserved. The prior STOP after the selector is explicit in code.

Stock uses IRQ 30 (vector `0x2e`, installed at +1c764, handler +645e). The handler snapshots and clears pending bits via +601a. The start, transfer, STOP and slave NACK events are in `IPD` bits 4, 2/3, 5 and 6 respectively. +155d6 discards both transfer return codes and returns the destination byte, which can be stale. Its guard can skip the transaction after two counted write failures. The direct reads in stock startup are status/power accesses to `0x0f0000`, `0x0f0001` and `0x020000`. [Stock startup trace](codec.md#startup-in-call-order).

## One address attempt with the codec left as found

The [handoff snapshot](audio-hardware.md#usb-handoff-on-hw-100) showed GPIO2.13 and GPIO2.12 as inputs, their output latches low and both pads high. The separate `ack` diagnostic checks these conditions again before doing anything on the bus. With headphones disconnected, its purpose is to find out whether any device already responds at the expected address. It leaves GPIO1.4, GPIO2.2, I²C1, muxes, clocks, reset and playback registers untouched.

The [driver](../board/src/bin/hello/ack.rs) uses GPIO direction changes to pull low or release. It attempts START, `66` (7-bit address `33`, write direction), one acknowledgement clock and STOP. There is no register selector or payload. On a clock timeout or contention it releases both directions without further signaling. This is an active bus test, with no guarantee that an attached device ignores an address-only transfer. The pad voltages and rise times have not been measured.

| Screen | Interpretation |
|---|---|
| ACK | SDA sampled low on clock nine. This does not identify the responder. |
| NACK | SDA sampled high. Power, reset, address, pull-ups and timing remain possible explanations. |
| PIN STATE | Mux, direction or latch differed from the required state. No START. |
| BUS LOW | The bus was not idle. No START. |
| SCL TIME | Clock did not rise within the polling bound. |
| RELEASE | Lines or directions did not return to the released state. |
| CONFLICT | SDA was low while sending a one. |

Run `PYTHON=target/board-venv/bin/python ./scripts/ack.sh` for offline checks. The [verifier](../board/hello/ack_verify.py) models the bus separately from the OLED. The OLED’s own acknowledgement is independent of the reported result. Any subsequent ID read requires a separate diagnostic.

**Hardware result, 2026-12-16.** On the USB-powered HW 1.0.0 Nano, the owner observed **NACK** with primary image `86094b6a6326e8bc8def752ce9ab0961f8f6ebb7ee7ea035d594041d733dd078`. The stock secondary and diagnostic both passed readback. This result means the initial guards passed, SDA was high on the ninth clock and the bus released. It does not rule out a device at this address when powered and out of reset. Stock uses the same write address after changing two GPIO states.

## Brief GPIO2.2 test

The separate [wake diagnostic](../board/src/bin/hello/ack/wake.rs) tests whether the address response changes during the [first stock pin sequence](audio-sequence.md#sequence-in-stock). Only use on the bench with the output jack empty. It actively changes pins with unconfirmed electrical functions. No codec register payload, audio stream or headphone enable command is sent. This does not guarantee analog silence.

1. Check the same bus conditions as the original address probe. Require the GPIO1 clock on, GPIO muxes selected, both control pins inputs with low latches and low sampled levels.
2. Hold GPIO1.4 low and drive GPIO2.2 low. Check both directions and levels after a nominal 2.13 ms delay. Raise GPIO2.2 and allow a nominal 21.85 ms before checking levels and trying one address cycle. Delays use 256 NOPs per iteration at the nominal 48 MHz plus loop overhead.
3. After any normal return from the attempt, lower GPIO2.2, wait a nominal 2.13 ms and return both pins to input before drawing. Check the latch and direction bits. The cleanup assumes CPU and MMIO progress. An unexpected fault or loss of power can interrupt it.

The address statuses above also apply. PIN GUARD means the starting conditions failed before changing the control pins. PIN LEVEL means the expected direction or level check failed. RESTORE means cleanup readback failed. Stop testing and keep the jack disconnected on a cleanup failure. An ACK would associate a response with this sequence without establishing the exact pin functions or part identity.

Run `PYTHON=target/board-venv/bin/python ./scripts/wake.sh` for offline verification.

**Hardware result, 2026-12-16.** The owner observed **ACK** on HW 1.0.0 with the output jack empty and primary image `2975c376b8527b88b1c9734f80570f2235c4fac00dc427a827c23ad48ce1696d`. The stock backup passed readback. This contrasts with the initial NACK. GPIO1.4 was held low, GPIO2.2 was driven high and the attempt occurred later in boot. Their individual effects remain unisolated. The ACK screen also implies the cleanup checks passed.

## Three-byte identification

The [ID diagnostic](../board/src/bin/hello/ack/id.rs) repeats the brief pin test and substitutes three reads for the single address attempt. For each index 0, 1 and 2, send `66 01 00 index 01` then STOP. Start a new transaction with `67`, read one byte and send master NACK followed by STOP. The four bytes after the write address are a 24-bit register pointer and a control byte. No register payload follows. Each START requires idle pads and every transmitted byte must be acknowledged. A failure discards partial results. The physical jack must stay disconnected.

The [CS43131 datasheet](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=113), §§4.13 and 7.1, gives a 20-bit identification field. The display shows all three raw bytes and checks `43 13 1x` with the reserved nibble ignored. Run `PYTHON=target/board-venv/bin/python ./scripts/dacid.sh` for the offline check. This GPIO path does not rely on the stock I²C controller or its interrupt handler.

**Hardware result, 2026-12-16.** The owner reported `43 13 10` and `CS43131` on the USB-powered HW 1.0.0 Nano. The three reads identify the device at `0x33` as `0x43131`. The primary image (`9e98e68`, SHA-256 `05b593d22eec7b4a36a52ea998c416a1f1049cd93ff75347e25982ef42a67d0f`) and unchanged stock secondary passed readback. This test sent no configuration data and did not exercise playback.

## Power and mute snapshot

Run `PYTHON=target/board-venv/bin/python ./scripts/dacstate.sh` offline. The separate `dacstate` build uses the same guarded wake and cleanup with the jack empty. It checks all three ID bytes before reading four more registers. A mismatched ID displays OTHER ID and skips those reads. Every access uses a selector and a single-byte read. No configuration payload, audio stream or output-enable command is sent. More reads extend the time GPIO2.2 is high.

| OLED column | Register | Raw value to capture |
| --- | --- | --- |
| PWR | `0x020000` | Power control |
| B | `0x090001` | PCM channel B level |
| A | `0x090002` | PCM channel A level |
| CTL | `0x090003` | PCM mute and ramp controls |

Compare PWR with the [offline driver's](../board/src/codec.rs) all-down assumption of `FE`. The screen reports all four bytes even for unexpected power values. A failed transfer replaces the entire snapshot with a status message. Investigate unexpected power before configuration. Register values alone cannot establish board-level output isolation or physical left/right routing.

**Hardware result, 2026-12-16.** On USB-powered HW 1.0.0 the owner observed `FE 78 78 A8` in PWR, B, A, CTL order. Primary `e6c4390` (SHA-256 `e7b9c36ea837bfd45f7e00f966c0175b623ffed6cd123a84deac76588d5f8359`) and the untouched stock secondary passed readback. All four bytes match the documented defaults. The [power register](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=115) has all seven power-down bits set, including headphone output. Both [PCM levels](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=128) are −60 dB. [Control](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=129) enables soft ramp and independent automatic mute with both manual mute bits clear. This is one snapshot during the wake sequence. It cannot establish whether the pin controls reset or power.

## Manual mute write and readback

The separate `dacmute` diagnostic performs one guarded configuration write per qualifying boot. Keep the headphone jack empty throughout. Run `PYTHON=target/board-venv/bin/python ./scripts/dacmute.sh` to emulate it offline.

1. Repeat the guarded wake and require the CS43131 ID, ignoring only the reserved nibble. Require the complete `FE 78 78 A8` snapshot. OTHER ID and BASELINE stop before configuration.
2. Send `S 66 09 00 03 01 AB P` once. The [8-bit control port write](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=60) sets both manual mute bits in register `0x090003`. The diagnostic sends no power, level, clock or playback configuration.
3. Read the four registers again. Require `FE 78 78 AB` for the numeric screen. READBACK means a completed read differed. A transfer fault can leave the write outcome unknown. There is no retry or compensating unmute. The same pin cleanup runs before display.

These values describe the interval before GPIO2.2 is lowered. They cannot prove retained mute, analog silence or output isolation. A reboot can repeat the test while the image remains installed.

**Hardware result, 2026-12-16.** On USB-powered HW 1.0.0 the owner confirmed CTL `AB`. The numeric screen in `fa841b8` requires the complete transition from `FE 78 78 A8` to `FE 78 78 AB`. This confirms both manual mute bits were set while power and levels read back unchanged. The first three bytes are inferred from the firmware check. Primary SHA-256 was `e6fb01d517e5f46c777473fdce8380ea079bdfa00b253637a4e88a34afe21dcd`. The secondary matched the stock backup.

## ID-only probe boundary

- **Compare three independently completed reads.** Use selectors `01 00 00 01`, `01 00 01 01` and `01 00 02 01` for registers `0x010000–0x010002`. The existing mock expects `43`, `13`, and `10` masked by `f0`, equivalent to the 20-bit ID `0x43131`. The two older IMG names under `target/ref` include `HIFIDAC43131`. The installed 1.6.0 [register usage](codec.md#what-the-registers-establish) independently supports that identification. [Mock ID check](../board/src/codec.rs#L146).
- **Establish codec readiness without starting audio.** The stock overlays drive GPIO1.4 low and GPIO2.2 high before +4162. The latter attempts `0x0b0000 = 0x1f` at +4174, delays and drives GPIO1.4 high at +4198 before continuing into audio configuration. The GPIO net assignments, polarities, rails and settle times remain unknown. The CS43131 timing summarized in the existing docs requires rails before RESET release, at least 1 ms RESET low and at least 1.5 ms after release before I²C. The first attempted stock write cannot establish an ACK or identify either GPIO. Establish the electrical idle state, pull-ups and voltage domain, board mute or output isolation, and codec control-port readiness in the intended boot path. [Power evidence](codec.md#what-the-registers-establish).
- **Require a bounded, exclusive controller path.** EchoLab's menu masks interrupts. A probe there needs verified ownership and direct pending-bit polling with a monotonic deadline, or a separately qualified IRQ/vector path. Require idle lines before START and explicit START, TX/RX and STOP completion, handle slave NACK separately from the master's deliberate final NACK, and accept RX data only after verified completion. Define cleanup and recovery for NACK, timeout and stuck lines, including release of both pads. Confirm boot handoff, APB rate and masked mux state before touching the bus. Keep the scope to selector writes and ID reads, with codec configuration and I²S/DMA outside the probe. [Menu entry](../board/src/bin/menu.rs#L87), [recovery limits](recovery.md).

## Offline evidence

Disassembled the saved 1.6.0 application slot after checking SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. M0 is at file offset `0xf8c`, length `0x266e4`, execution base `0x03050000`. Its code SHA-256 is `8a134e0975efbf21759a0dfbf6e6d44fbb4cb6d5f1aad4729adc73ee354ee63e`. See the [installed reference](image.md#read-only-installed-reference) and [retail comparison](audio-hardware.md#evidence-and-reproduction). Register names and behavior come from the local `target/ref/trm.txt` (RKNanoD TRM 1.0, chapters 2–4 and 22).

With the [board map setup](board-map.md#reproduce-offline) and local retail 1.6.0 IMG, review the path using these ranges.

```sh
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:155d6:1563c 0:1c610:1c62c 0:4f12:4f52 0:4df8:4e28 \
  0:1c6a6:1c6c2 0:4cac:4d44 0:1c6e4:1c746 0:460a:463e \
  0:1c97c:1ca1c 0:1cabc:1cac0 0:1cbc8:1cc0e 0:60d4:6198 \
  0:1cc28:1ccbc 0:6198:62b6 0:1cdbc:1ce08 0:1c86a:1c892
```

## One-shot load tone

**This diagnostic can produce sound on every boot.** Keep spare passive wired headphones on the desk away from ears. PCM mute and volume do not establish the level of the measurement stimulus. The board wiring and transient levels are unverified. Remove the load before subsequent resets.

The loadtone build (historical source: `../board/src/bin/hello/ack/id/load.rs`) uses [CS43131 §4.5.2](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=40) and [example 5-20](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=104). It checks the mute transcript, alternate input, initial clock selection and masks, then enables jack detection. It requests the stock crystal bias and waits for readiness before selecting direct XTAL with an assumed 22.5792 MHz clock. Normal playback stays powered down.

The chip measures DC on A first. Only a result in the diagnostic's 8–600 Ω window with plug and power checks passing permits one AC trigger at nominal 998 Hz (168 × 5.94 Hz, about ten cycles). LOAD A shows two hexadecimal words, DC then AC. Stock disables the internal detector, so its wiring is uncertain. XTAL FAIL indicates a clock check failure. LOAD OFF means shutdown could not be verified. Bus faults may prevent cleanup. The diagnostic requests measurement shutdown, returns to the internal oscillator, checks power and releases the wake pins. It does not exercise I²S, PCM streaming or normal headphone amplification.

Run `PYTHON=target/board-venv/bin/python ./scripts/loadtone.sh` offline for the bus and display tests.

**Hardware result, 2026-12-16.** With spare headphones connected, build `3465551` reported NO JACK. This excludes the AC trigger. That label covered the first plug check, the plug recheck after DC measurement and an unexpected power value before AC. The screen did not identify which condition failed.

The revised build checks the detector configuration (JACK CFG on mismatch) and captures [HP status bits 6 and 5](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=131) once on the internal oscillator and twice after crystal startup. JACK shows those three masked hex bytes in order when the two post-switch samples do not both equal `40`. Only stable plug status after clock startup permits DC measurement. JACK AFTER DC reports the last plug check separately from PWR CHANGE. Neither condition permits an AC trigger. An unchanged detector value with and without a plug would warrant investigating the board wiring. The CS43131 measurement engine requires plug detection, while ordinary PCM playback uses a separate path.

**Hardware result, 2026-12-16.** With spare wired headphones connected, HW 1.0.0 running `928e662` displayed `JACK 20 20 20`. The unplug bit was set and the plug bit clear on all three samples. The diagnostic reached XTAL ready, verified clock selection and power, then took the shutdown path before either DC or AC measurement. This confirms the ready indication, not the crystal frequency. The result alone cannot establish sense pin wiring or polarity.
The owner repeated the test with the jack empty and again observed `JACK 20 20 20`. Under this startup sequence the detector cannot distinguish these two states. Inverting the same readings would falsely accept an empty jack. Leave the impedance-test guard intact. Stock disables internal jack detection. No alternate sensor or wiring fault is established. Continue with the [internal I²S1 transmit test](i2s.md#internal-transmit-test).
