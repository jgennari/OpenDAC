# Echo Nano board map · HW 1.0.0 / SW 1.6.0

**Keep GPIO2.15 input-only in EchoLab.** Stock selects the same pad for wheel B and a display-startup pulse. The timer handler can change its direction during the pulse. The evidence supports a shared software address, but does not establish a wire to panel RESET. Ordinary display wake takes a different path. **The saved OLED profile byte also selects the wheel direction mapping.**

This is a static trace of FiiO’s retail image for the owner-reported versions. No device access, firmware execution or electrical measurements. High confidence below means a direct instruction or table relationship. Physical assignments remain hypotheses. See [controls](controls.md) for the host model and [OLED](oled.md) for command bytes.

| Signal | Evidence in 1.6.0 | Board interpretation |
|---|---|---|
| GPIO2.14 / .15 (B6 / B7) | Timer 0 samples both as inputs. Display init writes .15 as output. | Strong rotation evidence. Reset function unconfirmed. |
| GPIO0.24 / .25 (D0 / D1) | Both display START routines explicitly select GPIO and drive .24 as data, .25 as clock. | Strong software I²C evidence. Use 7-bit address 0x3c when decoding. |
| GPIO2.4 (A4) | Low in early setup and after standby commands, high before wake commands. | Display-related output. Rail, enable and reset are unresolved. |
| GPIO2.5 (A5) | High gives key mask 0x01 when allowed. Also checked during startup and after shutdown. | Leading candidate for the top Power press. No independent wheel click established. |
| GPIO2.6 (A6) | Driven high early, low on shutdown and some failed startup paths. | Likely power hold or enable. Leave untouched. |
| GPIO2.1 (A1) | Low gives 0x40, also produced by one ADC band. | OK event, plausibly side Play/Pause. Physical source ambiguous. |
| SARADC channels 1 and 2 | Two separate sets of key thresholds and event state. | Possible side keys or accessory controls. No pin or legend assigned. |

## Reproduce offline

Use the extracted NANOV160.IMG from [FiiO’s 1.6.0 ZIP](https://fiio-firmware.oss-us-west-1.aliyuncs.com/ECHO%20NANO/ECHO%20NANO%20V1.6.0.zip) linked in the [release thread](https://forum.fiio.com/note/showNoteContent.do?id=202605161533005115232). Work outside the checkout for the archive, IMG and optional virtual environment. The [read-only checker](../board/research/board_map.py) uses [stock.identify](../board/recovery/stock.py) and accepts only 1.6.0. Verified whole IMG SHA-256 is `a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730`.

From the repository root, set `IMG` to the extracted file path. The first command needs only Python. The optional disassembly examples use Capstone 5.0.6.

```sh
python3 -B board/research/board_map.py "$IMG"
work=$(mktemp -d)
python3 -m venv "$work/venv"
"$work/venv/bin/python" -m pip install capstone==5.0.6
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  1:e02:e8c 1:1138:1200 4:6c8:750 0:131dc:13218
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:15e38:15ee0 0:14172:14188 6:990:9a4 1:2fa:312 1:370:378
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  1:9f6:a20 32:2c40:2c48 32:2db0:2ddc 0:131d4:131dc 0:1328e:132d8
```

`M1+e02` means module 1, hex code offset 0xe02. Ranges take a decimal module number and hex start and exclusive end at instruction boundaries. The checker prints module file offsets and execution bases, decodes little-endian Thumb and annotates PC-relative word loads. Use the module number even when an execution address looks unique. M1, M6 and M32 all start at 0x030793e8. The checker resolves fixed data structures. Call order, conditional paths and physical interpretations below require inspection.

## Display dispatch and pin ownership

The display code is reachable through an indirect call. At M1+fe–106 the header word at IMG 0x6c supplies table offset 0x200. M1+1138–11b2 reads the module count, then 128 bytes at `0x200 + 8 + 91 × 32 + 0x1a4 = 0xf0c`. The first word is 1. The loader call at M1+1172 requests module 1 + 3 with flags 7 (M0+1b79c → +1b696). It copies the 60-byte record at `0xf0c + 8 + 1 × 60 = 0xf50` to 0x030742b8. **This selector chooses module 4. It does not choose the panel profile.**

| Record slot | IMG word location | Thumb pointer | Target and caller |
|---|---|---|---|
| +04 | 0xf54 | 0x03079149 | M4+6c8, called at M1+11f6–11f8 |
| +18 | 0xf68 | 0x03078ccb | M4+24a, called by M0+18bca before lowering GPIO2.4 |
| +1c | 0xf6c | 0x03078ce7 | M4+266, reached via M0+18bfc after raising GPIO2.4 |

The reset vector points to M0+161a6. Follow M0+1624a into M1+e02. The following sequence assumes each call returns normally.

1. M1+e04 calls M0+51c0. It drives GPIO2.6 high (+521c), GPIO2.4 low (+5384), sets .14 input (+5402) and .15 output high (+5448). The latter also calls the pull helper with zero.
2. M1+e10 loads settings. M1+e1c calls M1+a98. At +b26–b6a it selects GPIO inputs .14/.15 and seeds 0x0300cef0/1. At +b6e–b8c it installs Thumb handler 0x030660b1 on vector 0x23 and configures timer 0 with 400. M0+3afa–3b70 sets control bits 2 and 0, consistent with unmasked periodic operation ([TRM pp. 317–318](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=317)).
3. M1+e5a → M1+1200 → +1240 → M1+1138 dispatches init. M4+6ca–70a selects GPIO2.15, sets output **once**, writes high, low, high with delay arguments 10, 50, 10. M0+19238 loops on `floor(clock / 3000) × argument`. Timing depends on the clock and cycles per loop.
4. M1+e88 tail-calls M1+a98, reselecting and reseeding inputs. Independently, **every** M0+160b0 timer handler acknowledges timer 0 then branches to M0+131dc. It reselects GPIO and clears direction for both pins before reading .14 and .15 separately at +1320a and +13214.

If the handler runs after the one output setup, later writes change the data latch with the pad already in input mode. A full electrical reset pulse cannot be inferred from those writes. No local timer exclusion is visible in M4+6c8–70e. Actual interrupt delivery, external gating, pulls and net continuity remain unknown. M4+266–3ea configures the display on wake without this pulse or the ID read.

### Mux calculation

M0+4df8 takes bank, bit and function in r0–r2. It writes `(0x30000 + function) << (2 × (bit & 7))` to `0x50010000 + bank × 0x20 + (bit >> 3) × 4`. The upper half enables writes to the lower fields. Both uses of GPIO2.15 select function zero at 0x50010044, field 15:14 (write 0xc0000000). GPIO2.14 uses field 13:12 (0x30000000). Direction at 0x50030004, latch at 0x50030000 and external input at 0x50030050 are distinct (M0+8f88, +8fc2, +8fe2). See [TRM pp. 74–76](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=75) and [GPIO registers](../board/src/registers.rs).

M1+aa6 supplies zero in r2. M1+aec–b22 sets .5 and .1 as inputs and calls M0+15840 with zero for each. A cleared pull field enables the pad-defined pull at 0x50010050. Its direction depends on pad type ([TRM p. 79](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=79)). The display START routines M4+18 and M0+182ba set GPIO0.25/.24 to function zero at 0x5001000c, overriding the earlier function 1 at M0+5366–5376. Function 2 would instead select I²C2B with **opposite** clock/data assignments ([TRM p. 64](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=64)).

## Which OLED profile?

**Pages0To3 is the observed fallback. The active profile on the owner’s player is unknown.** M4+744 and +26a read 0x0300d3b6, i.e. settings base 0x0300d164 plus 0x252. M0+1851a uses the same byte for page addressing.

- M1+188–1ba reads a 0x800-byte buffer at SP+0x2c8 and checks a computed value and the `SAVE` and `INFO` markers. M1+1f0–240 compares five halfwords with header fields read via M0+1b5d4. Matching values branch straight to +30e. Otherwise r0 = 1 from +200 is stored at SP+0x51a by +2fe. M1+370–374 copies that buffer byte (offset 0x252) to the settings byte on both paths.
- M32+1abe stores zero for argument 1 and one otherwise, then calls wake. M0+212cc–21326 includes the byte in the 0x2d8-byte settings copy passed in a 0x800-byte save operation. Both shutdown call sites at M0+199f8 and +19fa6 call this routine. This supports persistence across boots. The release IMG alone cannot supply the unit’s saved value.
- The ID read goes to 0x0300d13b at M4+73e. At M9+21c–24e the 0xff branch clears **+0x247**, a different setting also checked by the channel 2 key path. Other results can lead to a choice via M9+0. Do not derive +0x252 from this ID check.

### The profile byte also selects wheel direction

**High confidence in the data flow.** The same setting changes how rotation is interpreted. An apparent direction mismatch could come from a profile mismatch. The mapping is reproducible without knowing which way the shaft turns.

- At boot M1+30e loads the settings base into ip, copied to r7 at +470. M1+9f6–a00 copies 0x2c8 bytes from r7 + 0x10 to SP via M0+7a36. The next copy goes to SP+0xce0, leaving that region intact. M1+a18 calls M0+131d4, a leaf that loads the word at SP+0x240 and extracts bits 23:16. Little-endian byte offset **0x10 + 0x240 + 2 = 0x252**. M1+a1c–a1e stores it as a word at 0x0300cf0c.
- M32+292e loads the same base into r5. The case at +2c40 calls the profile setter M32+1abe and branches to +2da4. M32+2db0–2dd4 repeats the stack copy and extraction, updates 0x0300cf0c, then calls the save routine. In both paths the second copy starts beyond the extracted byte.
- At M0+1323c–1328c an A transition ending at A=B with stable B increments the byte at 0x0300cef2 and clears its opposite. A transition ending at A≠B does the reverse. M0+13750 calls M0+1328e–132d6, which reads the selector at 0x0300cef0 + 0x1c. The table lists candidates before later filtering. M0+1397e–13982 also routes selector zero through the 04/08 swap at +13aa0.

| Profile byte | Display | A ends equal to B | A ends unequal to B |
|---|---|---|---|
| 0 | Pages2To5 | 0x40004000 | 0x40008000 |
| 1 | Pages0To3 | 0x40008000 | 0x40004000 |

Other byte values still select the nonzero OLED branch but bypass both wheel cases at +132a4. The consumer can clear queued counts at +132f2–132f8, so stock event totals need not equal counted edges. Physical clockwise direction and detent spacing remain unmeasured.

## Power, click and side controls

[FiiO’s guide pp. 2–3](https://fiio-instruction.fiio.net/%E5%BF%AB%E9%80%9F%E5%85%A5%E9%97%A8/2026/ECHO%20NANO.pdf#page=2) distinguishes top Power, rotary Volume and side Play/Pause for OK and long-press return. It assigns screen and lock actions to Power, including double press for lock, and specifies a three-second power hold. Keep the simulator’s wheel click abstract. Mapping it directly to the top switch could interfere with power handling.

**Power path.** M0+15be6 returns GPIO2.5 directly. M1+e36–e3e conditionally calls M0+16106 when setting +0x240 differs from 2. This startup check tests USB B-valid (M0+5590 reads 0x500100e8 bit 1, [TRM p. 101](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=101)). With USB absent it repeatedly checks .5, counts sustained highs past 600 and tracks low .1 separately. A failure path requests .6 low via M0+15aba. At shutdown, M0+140c0 references the powerdown log, +14172–14174 drops .6 and +14178–14186 loops while .5 is high before spinning. This makes .5 a strong Power candidate. It does not reveal the external latch or forced-restart circuit.

**Key schedule.** M1+b4e registers the object at 0x03005a40 (M0 initialized data, IMG 0x2d0b0). Its interval at +8 is 2 and callback at +0x10 is 0x03066097. SysTick vector 15 (M1+d2a) dispatches via M0+1a728–1a754. M0+16230–16240 and +1cee4 set a nominal 5 ms tick from the core clock, implying a 10 ms scan. Another path at +1adc8 passes 10 instead of 5. Use counts rather than fixed milliseconds. M0+16096 runs the main scanner, schedules ADC work and runs a secondary scanner. The wheel timer runs separately. The [interrupt table on TRM p. 18](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=18) assigns external IRQs 19 and 20 to timer 0 and SARADC, matching vectors 0x23 and 0x24 after adding 16.

**Main scanner in priority order** (M0+15e38–15ede, result at 0x0300d068)

1. GPIO2.5 high and byte 0x0300d041 zero gives mask 0x01. Otherwise GPIO2.1 low gives 0x40.
2. Otherwise the scanner requires a fresh channel 1 sample. M0+15386–153a0 selects a channel, +153dc–15408 stores data from 0x400d0000 and sets a ready bit. M0+15456 consumes that bit and +1546c reads the halfword at 0x03007c90 + 2 × channel ([TRM §17.4](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=312)). The initial channel table is 1, 2, 1, 0. M0+15352 selects from it internally, so the arguments at +1609c and +160aa alone do not establish which conversion runs.
3. Channel 1 uses a running minimum at 0x0300d088, initialized to 1024 at M1+b90. Raw values ≥1020 reset the minimum to 1024 and take the release path. The remaining comparisons operate on the smaller of sample and stored minimum.

| Effective count, decimal inclusive | Stored mask, hex |
|---|---|
| 0–69 | 08 |
| 70–183 | 04 |
| 200–319 | 40 |
| 320–409 | 02 |
| 450–549 | 1000 |
| 1001 and above | 00 |
| 184–199, 410–449, 550–1000 | No new store, previous result survives |

The gap case returns success via +15ede → +15ea6. No fresh sample returns −1 via +15e70 → +15ea8, skipping processing. These are distinct from release.

**Event routing.** M0+15f76–16094 skips pending events, marks press at count 2 and long press at 20, then checks repeats every 8 counts. Mask 0x01 receives extra handling at +15ffc–1603a. Releases use high nibble 4 (short) or 5 (long). M0+1394c–1397c reads the event from 0x0300d064. +13aa0 can swap 0x04 and 0x08, and +13abe–13b1a collects 0x01 and 0x40 releases separately. A single 0x01 count at +137de–13852 can set flag 0x17 or 0x19 depending on display state. A single 0x40 count at +1392e–1393c produces 0x40000040. M6+990–9a2 tests that value and the ID byte. Its 0xff branch at +9ea references `KEY_VAL_OK_SHORT_UP`. This identifies the logical OK event without uniquely locating the switch.

**Secondary scanner.** M0+15d02–15d7e consumes channel 2. It decodes when (0x0300d13a equals 1 and 0x0300d040 is below 2) or settings +0x247 equals 1. Counts 0–15, 16–45, 46–100 and >100 map respectively to 0x200, 0x80, 0x100 and zero. Its event and status words are 0x0300cf04/08 (consumer M0+139f4–13a08). Neither ladder establishes a separate wheel switch.

## Next discriminating tests

1. **Offline first.** Replay the main scanner with raw samples 1023, 210, 390, 1023, 390. Expect masks 0, 0x40, 0x40, 0, 2. Test a gap after release, missing-ready, pending-event suppression, simultaneous .5 high and .1 low, and both direction settings. Preserve logical Power separately from OK.
2. **If passive stock captures become available**, align a cold boot and ordinary screen wake on GPIO0.24/.25, GPIO2.4, GPIO2.14/.15 and a separately identified panel reset contact. Decode 0x3c writes with control 00. A1/C8, A8 1F, D3 10 and B0–B3 support Pages0To3. A0/C0, A8 3F, D3 00 and B2–B5 support Pages2To5. Ignore the standalone A0 before the ID read. Compare full command sequences and page ranges.
3. Compare .15 and panel reset during startup and slow rotation at different wheel positions. Record which A/B transition goes with a clockwise detent and which way the menu moves. Use the captured profile to predict the candidate event code. The code alone does not establish menu direction. A reset pulse that follows .4 while .15 shows ordinary quadrature would weaken the direct-reset hypothesis. A correlated startup edge alone cannot prove continuity. Check a schematic or trace continuity on an unpowered board for isolation before considering any output.
4. Compare short top presses, side Play/Pause and each rocker direction individually with rotation held still. Look for .5 high, .1 low and distinct analog plateaus. Correlate with the visible stock action. A separate click requires an independently changing input. Restrict future observation to passive capture, with no forced power holds, pin driving or audio output.
