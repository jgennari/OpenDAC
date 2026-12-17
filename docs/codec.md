# Echo Nano 1.6.0 DAC control

**Bench update, 2026-12-17.** Five owner-authorized, unloaded exceptions reached muted headphone power-up. [Shutdown verification failed](rail-bench.md#fifth-physical-amplifier-run). No tone was attempted. The normal policy below remains in force.

**Keep hardware audio disabled.** At centered balance, stock startup requests 0 dB on both PCM channels, leaves the manual mute bits clear and eventually requests headphone power. The [Rust codec module](../board/src/codec.rs) models digital setup with all power-down bits set and implements a shutdown sequence over a caller-provided control bus. Neither path is wired into board firmware.

## Muted analog preparation

The [Live gain check](deploy.md#muted-stereo-volume-check) exercises both PCM volume registers while the headphone stage stays down. It uses the diagnostic GPIO bus and the shared [bench attenuation](../board/src/codec/gain.rs). The separate [startup executor](../board/src/codec/startup.rs) requires prior external supply verification, running clocks, output isolation, a muted PCM path and low analog gain. It keeps both channels muted. No driver currently establishes those external conditions on the Nano. See [analog evidence](analog-evidence.md).

The [cycle test](../board/tests/codec_cycle.rs) runs gain staging, headphone startup and shutdown against a single simulated register bank. It checks that missing supply evidence blocks startup even after successful gain readback. Run it with `cargo test --offline --locked -p echolab-board --test codec_cycle`.

## Reproduce offline

Use the [board map environment](board-map.md#reproduce-offline) with Capstone and a local 1.6.0 IMG. The [extractor](../board/research/codec.py) reads only M0, file offset `0xf8c`, length `0x266e4`, SHA-256 `8a134e0975efbf21759a0dfbf6e6d44fbb4cb6d5f1aad4729adc73ee354ee63e`. This range also matches the [verified installed slot](audio-hardware.md#evidence-and-reproduction). It checks that code range only. It never executes firmware.

```sh
"$work/venv/bin/python" -B board/research/codec.py "$IMG"
"$work/venv/bin/python" -B board/research/codec.py "$IMG" --filter 4 --gain 1 --balance 9
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:4162:41c2 0:3e86:40c0 0:4158:4162 0:15518:1563c 0:1564a:1573e 0:1577e:1580c
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  11:69a:748 33:237e:23e0 0:158dc:158e6 0:19214:1924c \
  33:2f80:2fd8 0:3e5e:3e86 0:19ae6:19b2e
cargo test --locked -p echolab-board --lib codec::
cargo check --locked -p echolab-board --lib --target thumbv7m-none-eabi
cargo clippy --locked -p echolab-board --lib --tests -- -D warnings
```

The extractor follows manually selected straight-line ranges and resolves immediate arguments and PC literals. It prints M0 call offsets, including tail calls. Its defaults select filter 0, gain byte zero and centered balance 12 for comparison. Actual user settings, acknowledgements and read values are unknown. The rate, level-zero and conditional exit listings are independent calls. Only the first section is the startup path.

For a regression check, pipe the default extractor command into `shasum -a 256`. Both installed backups gave `3856ab4ccc662633c86c031be1ef6a74d2bc295e419a16b7353deb4ac260ce56` with Capstone 5.0.9 and LF line endings. The second example should change 90000 to 22, 90002 to 03 during initialization and 80000 to 31. Level zero should still give FF on both channels.

## Startup in call order

For M0+4162 → +3e86, assuming stable settings in range and successful transfers, expect **41 writes, 7 reads, 7 delay calls and two groups of three GPIO calls**. Hex register and data bytes below omit leading address zeros. Each comma-separated value after a register advances one address, with a separate transfer each time. R denotes a read. Delay arguments are decimal.

| M0 call offsets | Ordered actions |
|---|---|
| 4174–419c | B0000=1F, +19238(80), GPIO1.4 mux 0 / output / high, enter +3e86 |
| 3e8e–3eb6 | 20052=02, R F0000, F0010=E7, 20000=F6, R 20000 |
| 3ebe–3f30 | 1000C=04, 40010=01,00,08,00,1F,00,3F,00,0C,0A, 50000=00,00, 5000A=07,0F |
| 3f42–3f8a | 90000=02/42/82/C2/22 for byte +244 equal to 0/1/2/3/4 respectively. Other values skip this write |
| 3f92–3fba | 90001=00,00 at center, 90003=AC,02, B0000=1F, +19238(80) |
| 415c or 3fcc | 80000=10 for +245 zero, otherwise 31 |
| 3fd6–400a | D0000=04,00, R F0000, R F0001, F0010=87,07, R F0000 |
| 4012–4036 | 10006=04, 1000D=02, 10010=99, 180000=45, 10010=00 |
| 4042–4064 | R 20000, +19214(100) twice, write that byte AND BF to 20000 |
| 406c–40a0 | 10010=99, 80032=20, R 20000, +19214(100) twice, write the new byte AND EF to 20000 |
| 40a6–40b6 | +19238(10), 80032=00, 10010=00 |
| 41a6–41be | GPIO1.4 mux 0 / output / high again |

The settings base is `0x0300d164`. [Transport evidence](audio-hardware.md#from-an-audio-overlay-to-the-dac) gives I²C1 and write byte 66 (7-bit 33). +15518 sends the 24-bit address high byte first, control 01 and one data byte. +155d6 sends the four-byte selector via +1c97c then requests one byte via +1cc28. This establishes call boundaries only. Control 01 selects byte autoincrement. Stock forces 5000A/B to 07/0F. After two counted write failures it skips further transfers. The read helper ignores transfer return codes and can return stale storage. The trace assumes neither failure nor concurrent modification.

## What the registers establish

Register interpretations below use the [Cirrus Logic CS43131 datasheet, DS1155F2](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf), especially §§7.1, 7.3, 7.5 and 7.6. The [hardware ID read](audio-bus.md#three-byte-identification) confirmed the CS43131 on HW 1.0.0.

**Reset and power.** M11+6b2 and M33+23a4 drive GPIO1.4 low, then GPIO2.2 high, wait with +19238 arguments 2, 1 and 8 and call +158dc. That helper writes 76 to 4012000C, a watchdog restart per [RKNanoD TRM chapter 20](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf). M0+19b0c and +19b2a drive both pins low in that order. GPIO2.2 rises before the first DAC write and is a supply or reset-release candidate. GPIO1.4 stays low through that write and rises immediately before further writes. A direct active-low RESET there would make the first write suspect and leave no explicit post-release wait. Neither assignment is proven. The part requires VP first and last, other rails present before RESET release, at least 1 ms RESET low and 1.5 ms after release before I²C (§§3, 5.2). Address 33 predicts ADR tied to VL per table 4-12. Check the actual nets and timing before relying on any of these inferences.

**Clocks.** 20052=02 requests 15 µA crystal bias. 20000=F6 starts XTAL with PLL, ASP and headphones still down. 10006=04 selects direct MCLK/XTAL with a 22.5792 MHz expectation. No PLL start occurs here. The last F0000 read precedes the clock switch, but +400a does not branch on XTAL ready/error bits 4/3. The datasheet example in §5.13.1 checks readiness. The [jack test](audio-bus.md#one-shot-load-tone) saw XTAL ready and verified clock selection. Frequency remains unmeasured.

40018=0C makes ASP a clock input with inverted SCLK input polarity. 40019=0A starts on falling LRCK with 50% duty and one serial clock of delay. 1000C=04 and 5000A/B=07/0F select 32-bit samples on opposite phases. The programmed 1/8 ratio cannot establish incoming SCLK in this mode. At 48 kHz, two 32-bit slots predict 3.072 MHz. **Startup never writes 1000B**, whose reset value selects 44.1 kHz. M11+744 passes a stream field after the brief [48 kHz TX interval](audio-hardware.md#from-pcm-to-the-transmit-fifo). For 48000, +1564a repeats 5000A/B then branches at +156be to +1570e and writes 1000B=02. This rate is legal with either internal MCLK family (§7.1.7).

**Mute and gain.** 90001 is B and 90002 is A. +15518 adds the positive part of balance minus 12 to B and of 12 minus balance to A, retaining the low byte. FF bypasses balance. +15794(0) writes FF to both, the documented digital mute. Each normal step attenuates by 0.5 dB from 00. AC at 90003 enables soft ramp and linked automatic mute after 8192 qualifying samples, with both explicit mute bits clear. 90004=02 swaps channels. The calibration sequence in §5.11 is absent from this span, so physical left/right mapping needs confirmation. D0000=04 disables internal jack detection and D0001 is documented read-only despite the attempted write.

80000=10 requests 1 V full scale. 31 requests 2 V with HV_EN set. B0000=1F selects adaptive Class H, high voltage and external VCPFILT mode. The datasheet restricts high voltage to VP of at least 3.3 V and loads of at least 600 Ω. Full-scale settings must change with PDN_HP asserted. +1577e alone provides no such interlock. Actual rails, external components and load are unknown. Neither branch establishes a safe listening level.

**Power transitions.** Assuming matching readbacks, F6 becomes B6 (ASP up), then A6 (headphones up). The purpose of 180000=45 remains unresolved. Stock applies 80032=20 after ASP power-up. Example 5-5 applies it before ASP and waits 12 ms after headphone power-up. Stock's +19238(10) is an uncalibrated loop, distinct from +19214. At M33+2f9a the zero flag byte at 0300D0CC can select +3e5e. Its attempted writes are F0010=00, 20000=10, F0000=FF, 20000=40. The final full-byte write clears PDN_HP. GPIO2.2 can subsequently fall at +2fd4. This path cannot establish safe shutdown or completion of the external VCPFILT sequence (§5.8.1).

## Mock boundary

`MockBus::prepare_48k` expects ID bytes 43,13,1x and power FE. It models level zero, explicitly sets both manual mute bits (AF), copies the 15 format writes and repeats the three rate writes. Each group has scripted readback, followed by a final power check. The ID checks, power checks, manual mute, ordering between groups and verification reads are local safeguards. The driver omits stock clock, power, gain, swap and undocumented writes. It cannot drive pins or prove analog silence.

The tests independently specify all 73 transfers, inject failure at each index and truncate or corrupt each of 26 replies. Any fault ends the attempt with its trace intact. Retrying requires a fresh mock. A real design would also need independently verified muting during bus loss, external supply sequencing, clock validation, shutdown and [recovery](recovery.md).

## Muted PCM shutdown over the control bus

`codec::shutdown::Shutdown::new(io)` accepts an `Io` implementation for verified output isolation, I²C writes and single-byte reads, and calibrated minimum waits. `run()` is single-use. The caller supplies exclusive access to the CS43131, including read-to-clear status, confirms independent output isolation that survives a bus or codec fault, and keeps supplies and PCM clocks valid throughout the attempt. The entry state requires HP and ASP powered and DSD powered down. [Rail policy](rails-policy.md)

The executor sends the four-byte register selector and one-byte receive as separate transfers to seven-bit address `0x33`. It applies the vendor pop-free writes, sets and verifies both PCM mute bits, and waits at least 150 ms. It then unmasks PDN_DONE, discards the first status sample and requires PDN_DONE clear on the second. After the acknowledged and verified PDN_HP write and an 8 ms minimum guard, it accepts a fresh PDN_DONE in up to 101 samples with 1 ms minimum spacing. After the event it verifies headphone power-down again, asserts and verifies PDN_ASP, and restores the saved interrupt mask. [CS43131 datasheet, §§4.3.4 and 5.8.1](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf)

`State::PcmDown` confirms HP and ASP power-down and mask restoration. PCM mute and the vendor pop-free settings stay applied. External supplies, Class H and high-voltage mode, reset and board GPIOs remain under the [rail policy](rails-policy.md). The executor leaves status writes out of the sequence. The stock USB capture found PDN_DONE clear at both sampled points and yielded no valid elapsed time. [USB capture](usb-capture.md#timing-and-pdn_done)

An isolation, bus, wait, readback or clock fault, stale PDN_DONE or exhaustion of the poll latches `State::Fault` and ends the attempt immediately. The last operation may already have partially taken effect. The poll cap bounds operations. A wall-clock upper bound depends on the caller bounding each transfer and wait. The tests use scripted transfers and waits, with success on the first and last samples and failure injection at every operation of the delayed-success path.

```sh
cargo test --offline --locked -p echolab-board --lib codec::
```

## Stock scope reference and amplifier prerequisites

On HW 1.0.0 with stock 1.6.0, the owner reproduced the 1 kHz tone
with the OLED disconnected. The stereo 48 kHz reference WAV alternates
silence and a −12 dBFS sine. With the scope and probe both at 1×, the
TRS tip relative to sleeve measured about 600 mV peak-to-peak, rising
to about 1.4 V after increasing volume. The volume setting was not
visible. Assuming the latter reading was peak-to-peak, that is about
495 mV RMS or 1.97 V RMS extrapolated to full scale at the same gain.
An earlier 66.6 mV reading used mismatched probe scaling.
This high-impedance observation does not measure loaded power,
the other channel, startup transients or the internal supply voltages.

The stock write B0000=1F and subsequent GPIO1.4 transition are consistent
with external supply control. A GPIO readback alone cannot identify the net.
Before reproducing that sequence, obtain a board schematic or identify
the enable and both supply test points from board evidence. Compare a
stock startup and shutdown with [CS43131 §4.3.4](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=36).

- Confirm the external supplies start in high impedance. Allow at least
  8 ms after the acknowledged EXT_VCPFILT and HV_EN write before rail enable.
- Confirm VCP_FILT+ exceeds +2.6 V and VCP_FILT− falls below −2.6 V before
  powering the amplifier. Operating targets are ±3.0 V with 5% tolerance.
- On shutdown follow the external-mode PCM sequence in §5.8.1. Check
  PDN_DONE and allow at least 8 ms after the acknowledged PDN_HP write
  before removing the supplies. Confirm high impedance before clearing
  EXT_VCPFILT and HV_EN. Zero volts alone cannot establish high impedance.

See the [stock rail analysis](stock-rails.md) for the clock model, GPIO call sites and conditional shutdown order.

## Patched PCM output on hardware

A second diagnostic image based on 1.6.0 generated PCM inside the two
stock playback buffer routines, using stock DAC initialization and
amplifier power sequencing. The primary slot readback matched the
diagnostic image and the secondary slot matched stock. With the OLED
disconnected, the owner observed square-wave output at the headphone
jack. The scope displayed about 49 mV peak-to-peak. About seven cycles
span 20 ms on the grid, which suggests the 128-frame generator rather
than the 64-frame generator. The source track and exact frequency are
unconfirmed. The stock power sequence was still in use.
