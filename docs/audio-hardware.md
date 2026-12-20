# Echo Nano audio and music feasibility · HW 1.0.0 / installed SW 1.6.0

See [stock driver reuse and hybrid PCM](stock-options.md) for the offline comparison, memory budget and USB constraints.

**The owner observed the [first independent scope burst](rail-bench.md#first-independent-scope-burst) at the Nano jack. Listening tests remain blocked.** Stock provides concrete evidence for I²C1 control, I²S1 transmission and DMA. We still lack verified board power, reset, mute, gain and shutdown behavior. A software volume of zero cannot establish analog silence. Keep [Hello](hello.md) unchanged and audio disabled. [Recovery after a valid application crashes](recovery.md) also remains unresolved.

**Music adds an independent storage milestone.** A read-only card reader and streaming PCM WAV player can be developed against synthetic media now. The [desktop player](music.md) decodes entire tracks and depends on host services. Even one second of stereo 16-bit PCM at 48 kHz takes 192,000 bytes. The [split SRAM domains](standalone.md) and unknown loader reservations rule out using the desktop memory budget. The shared UI and [signal generator](audio.md) are reusable.

The [control bus trace](audio-bus.md) identifies GPIO2.13 and GPIO2.12 as SCL and SDA for address `0x33`. The [startup and shutdown trace](audio-sequence.md) places a GPIO2.2 transition before the first DAC write attempt and GPIO1.4 after it. Both [raw input observations](adc.md) (`3F4B` and `FF4B`) showed bits 13 and 12 high and bit 2 low while the diagnostic was running. These snapshots are consistent with idle lines. They cannot establish the pull-up source, reset state, or codec readiness.

## Silent 1 kHz refill benchmark

Run `PYTHON=target/board-venv/bin/python ./scripts/pcm.sh` to build and check the PCM diagnostic (historical source: `../board/src/bin/hello/pcm.rs`) offline. The separate `pcm` image uses the Hello startup, wheel-left OLED orientation and SysTick. It generates four 480-frame stereo PCM16 buffers in RAM at a nominal 48 kHz, including the attack and an explicit stop fade on block four. It leaves the result on screen. It has no audio peripheral, DMA, card, charging or shutdown driver.

- **HASH** should read `D37C3869`. Starting at `811C9DC5`, XOR each successive left and right sample as an unsigned 16-bit word, then multiply by 16777619 modulo 2³². The native and emulated builds must agree.
- **MAX** reports the largest observed core-cycle count around one fill, including timer overhead and excluding the hash and display. The timer stops after each fill. OVERFLOW invalidates the measurement. At a verified core frequency of F Hz the budget for 10 ms is F/100 cycles. The core frequency at Loader handoff remains unmeasured.
- The verifier supplies synthetic counts with a peak of 321000 to test maximum selection. This number is not a performance estimate. It checks OLED traffic and rejects unexpected peripheral accesses. A successful bench result only covers PCM generation for this workload. Real-time delivery also depends on DMA, clocks and concurrent work.

**HW 1.0.0 bench result, 2026-12-16.** On USB power, the primary image `4909a1a7d31112a0e5e050428d3f5641f973372adbc656c71a264efb67ea01bc` displayed MAX 74,014 and HASH `D37C3869`. Both slots matched their expected images on readback. Assuming the same nominal 48 MHz as the subsequent USB handoff snapshot, that is 1.542 ms, or 15.42% of the 10 ms refill period. This is the maximum of four fills on one run. It excludes output, mixing, UI and storage.

## Loader clock and pin snapshot

Run `PYTHON=target/board-venv/bin/python ./scripts/snapshot.sh` for the offline check. The snapshot image (historical source: `../board/src/bin/hello/snapshot.rs`) reads 15 configuration and GPIO words once before the Hello OLED setup. It does not change clocks, reset lines or audio pins, access the I²C controller, or send a codec command. Installation still replaces the primary application. Read each row from left to right in the wheel-left orientation. Values are low 16 bits unless specified.

| Row | First | Second | Third | Fourth |
|---|---|---|---|---|
| 1 | APLL_CON0 | APLL_CON1 | APLL_CON2 high | APLL_CON2 low |
| 2 | MODE | CLKSEL0 | CLKSEL1 | CLKGATE8 |
| 3 | GPIO1A mux | GPIO2A mux | GPIO2B mux | IOMUX_CON |
| 4 | GPIO2 latch | GPIO2 direction | GPIO2 pad levels | SOFTRST1 |

Use the RKNanoD TRM §§3.7 and 4 with the [bus trace](audio-bus.md) and [GPIO sequence](audio-sequence.md). The register values describe the configured clock path at this boot. They cannot measure oscillator accuracy, determine the electrical function of a net or prove codec power.

### USB handoff on HW 1.0.0

The owner photographed this screen on 2026-12-16 after the snapshot image (`2f68c1d1758b53e990f3c7ecf2bd9bec0c1e29d404c333f59a7837fb8d376bb8`) and stock secondary passed full readback.

```text
4020 9501 0000 0001
0001 0330 0100 0000
0000 0000 0000 0000
0040 0040 FF4B 0000
```

- APLL reports lock and integer mode. With a nominal 24 MHz reference, REFDIV 1, FBDIV 32 and both post-dividers 4, the output is 24 × 32 / 1 / 4 / 4 = 48 MHz. MODE selects normal operation and CLKSEL0 selects PLL with system divider 1. CLKSEL1 divides by two for a nominal 24 MHz APB. This supersedes the 96 MHz estimate for this handoff. The menu and PCM images select the processor clock for SysTick.
- CLKGATE8 bit 4 and SOFTRST1 bit 11 are clear. I²C1 is ungated and out of controller reset, but the mux has not selected its C route. GPIO2.12 and .13 are inputs reading high. GPIO2.2 is an input reading low. Only GPIO2.6 in the low half is an output, latched high. GPIO1.4 mux is GPIO, with direction and level unknown. These readings do not establish the state of the DAC reset or external mute.
- If this APB clock is retained, the [stock divider calculation](audio-bus.md#pinmux-and-clocks) gives 375 kHz for a requested 400 kHz bus. This is a prediction for a future transfer. No DAC transaction occurred.

## Evidence and reproduction

Static Thumb inspection only. No firmware execution, device access or flashing. Both local 11 MiB application backups hashed to the [recorded slot digest](recovery.md) `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. I compared the following complete code ranges against the hash-checked retail NANOV160.IMG. All three matched. The full slot differs from the retail payload, including the headers. No card contents or private dumps are needed to reproduce these observations.

| Module | File offset | Execution base | Code bytes (hex) |
|---|---:|---:|---:|
| M0 | 0xf8c | 0x03050000 | 0x266e4 |
| M11 | 0x54acc | 0x0307a64c | 0xb3c |
| M33 | 0x77d5c | 0x03080440 | 0x44f8 |

Use the [board map setup](board-map.md#reproduce-offline) with the verified retail IMG and Capstone. Module offsets below are hex. The checker expects the whole retail file. Its literal annotations omit some conditional loads.

```sh
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  33:2350:2414 11:6c0:748 0:4162:41c2 0:15518:155d6 0:1c610:1c62c 0:1c86a:1c894 0:3f8e:3f9e
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:9dd6:9e2c 0:6924:698e 0:194a6:19520 0:19910:19952
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:7320:734e 0:12004:12074 0:1172e:11776 0:11528:115ae 0:9abc:9adc 0:abf6:ac30
```

Register interpretations use the local copy of the [RKNanoD TRM](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf), especially chapters 2, 4 (mux fields), 8, 10, 13 and 22. The manual describes silicon capabilities. The following stock observations are for comparison with future evidence only.

## From an audio overlay to the DAC

1. **Conditional entry.** M33+237e checks byte `0x0300d0cc`. The zero path sets it, drives GPIO1.4 low and GPIO2.2 high, then calls M0+19238 with 2, 1 and 8, M0+158dc and M0+4162 at M33+23dc. M11+6ca–6ea also reaches +4162. These are overlay paths, with no claim that either runs unconditionally at loader handoff. The delay arguments are [uncalibrated](panel-startup.md).
2. **Control sequence.** M0+4162 clears state bytes at `0x0300426c` +1 through +3, calls the register writer for register `0x0b0000`, waits with argument 80 and raises GPIO1.4. It calls +3e86 and drives .4 high again. The sequence includes reads via +155d6, including `0x0f0000` and `0x020000`, and branches on settings +0x244 and +0x245. GPIO1.4 is adjacent to the audio pins but remains under GPIO control here. Neither its purpose nor that of GPIO2.2 is established.
3. **Transport.** M0+15518 builds a three-byte register address, most significant byte first, followed by 01 and one data byte. It calls +1c56c with arguments (5, 0x66, 400), then +1c97c with controller index 1 and length 5, then +1c794. Selector 5 indexes the branch table at +1c582, landing at +1c610. GPIO2.13 and .12 select function 3, I²C1C SCL and SDA respectively (TRM p. 76). The base table at `0x03073788` selects `0x40050000`. The address byte is saved at +1c6ea and passed at +1ca00 through +636c to +60d4. Mode 3 places 0x66 before the payload, consistent with **7-bit address 0x33**. This is separate from the [OLED bus](board-map.md). The 400 argument is a divider input, with no measured bus speed. Teardown at +1c86a–1c892 returns both pins to GPIO inputs. A static pin snapshot between transfers could miss the bus.
4. **Failure and level.** The controller path installs vector 0x2e (+1c764) and polls completion state (+1c9c4). The writer increments a counter on nonzero transfer results and skips transfers once the counter reaches two. M0+15794 maps level zero to 0xff for both 0x090001 and 0x090002. In contrast, initialization at +3f8e–3f9a passes zero as the raw data for those registers. Copying initialization alone would bypass the level-zero mapping. The writer applies asymmetric adjustments around settings byte +0x24d = 12 except for 0xff. M0+1564a separately selects rate-dependent values for 0x01000b. These patterns support the [CS43131 identification](standalone.md). They do not verify a chip ID, hardware mute or a safe output level.

## From PCM to the transmit FIFO

- M33+23e0–2410 and M11+70c–73c pass (1, 2, 1, 48000) and additional stack arguments to M0+9d3c. Selector 2 takes +9dd6, choosing function 1 on GPIO1.0, .2, .1 and .3. The TRM maps these to I²S1A CLK, SCLK, LRCK and SDO. Clock and reset helpers precede +9efc → +6924.
- At M33+236c r7 is zero, so the stack arguments are (0, 0x17, 0). The 0x17 branch at M0+695c sets the low five width bits to 31, consistent with **32-bit slots** (TRM pp. 266–268). M0+662a returns 0x00033f3f for 48 kHz at +6700–670c. The transmit divider implies 64 serial clocks per frame, predicting 3.072 MHz SCLK. Verify actual clocks and framing independently. +67ce(1,4) enables transmit DMA and starts TX, then +6880(1,4) stops TX after a delay argument of 100. This short sequence alone does not demonstrate sustained playback.
- M33+10f8 selects a rate, then +1130 calls M0+194e8 with width from stream field +0x9c. Its 16-bit path walks backward, placing each halfword in the upper half of a word and clearing the lower half. Test expansion with signed edge values and distinct left/right samples. Reserve twice the source byte count before expanding.
- M0+194a6 and +19928 pass buffer and length fields at `0x0300d7e8` +0xc and +0x1c, destination `0x40030024` and preferred channel 5 to +1c2c4. Both form the Thumb callback for +194a6. The allocator checks DMAC1 state and can seek another channel. **Channel 5 differs from hardware request 2** for I²S1 TX (TRM table 2-2). The detailed TXDR description gives +0x24, matching stock despite the conflicting summary range at +0x400. Descriptor format, transfer units, completion ordering and underrun recovery still need verification.

## From a card to sectors

M0+1b7dc matches the high half of a device ID to record +0x24 in two 0x28-byte records at `0x03073a28`. M0+1b7f6 dispatches reads through +4. The separate +8 operation is outside the proposed reader.

| File record | ID high half | Setup | Read | Interpretation |
|---|---:|---|---|---|
| 0x249b4 | 3 | M0+11ec8 | +11250 | Controller 1, eMMC path with internal offsets and header checks |
| 0x249dc | 4 | M0+7320 | +1172e | Controller 0, removable SDMMC path |

- **Bus.** +7320 binds state at `0x0300c7d8` to entry zero of `0x030057d0`. +1239e → +12004 takes the zero branch at +1204a. The masked mux fields select GPIO1.5–.7 for CMD, CLK and D0, then GPIO1.8–.10 for D1–D3. These share mux registers with other functions. +11840 selects controller/FIFO pairs `0x60020000/+0x200` or `0x60030000/+0x200`. The installed application slots do not provide a card filesystem.
- **Presence.** The second record's +0x10 points to +117c0 → +11a64 → +9abc. GPIO0.11 is sampled twice and the second low sample returns present. +11a64 tracks changes and clears the change flag on query 2. A missing card invalidates state at +117d4. This identifies a software detect candidate. Card power, electrical pulls and debounce remain open.
- **Read.** Record +0x14 leads to +738c → +120d2(0,0). On success +12178 installs Thumb pointer `0x03061529` at state +0x20. +1172e checks capacity, chooses sector or byte addressing from flags masked by 0x84 and calls this pointer. +11528 uses 512-byte blocks, encoded command words ending in 17 or 18 decimal (low six bits), and a stop path ending in 12 for multi-block transfers. All go through +11aa8.
- **Filesystem.** +abf6 checks the 0xaa55 trailer and compares 11 bytes against the exFAT boot prefix at file 0x24410, then falls back to +ab4a on mismatch. This identifies a probe only. The owner's card format, partition layout, directory support and sustained read latency are unknown.

## Practical acceptance tests

1. **Host PCM first.** Feed the shared generator into a mock two-buffer sink. At 480 stereo frames per buffer, two expanded buffers cost 7,680 bytes and each refill has 10 ms. Check sample order, silence before start, fade to zero, stalled completion and zero-fill on underrun. Budget stack, descriptors and DMA-visible RAM separately. Measure render time before relying on real-time synthesis.
2. **Storage in isolation.** Use a read-only 512-byte block interface backed by synthetic images. Test capacity overflow, short reads, removal and stale handles. Start with a known filesystem fixture and one 48 kHz stereo PCM16 WAV. Parse RIFF chunks with padding and bounds checks. Stream 192,000 source bytes/s into the same sink. A 16 KiB source ring covers about 85 ms of stalls when full. Verify fragmented reads, pause, end-of-file and cancellation before adding browsing or compressed decoders.
3. **Hardware gate.** Obtain a schematic or existing passive stock traces covering startup, play, stop and shutdown. Resolve supply sequencing, reset, mute, jack routing, gain, clock source, control acknowledgements and card power. Independently establish loader state, recovery, interrupt ownership and DMA bounds. Only after those checks and separate hardware authorization should testing progress from muted clocks and zero samples to a measured low-level tone on a test load, then read-only WAV playback.

## Embedded software checks

The [PCM pipeline](../board/src/audio.rs) renders finite stereo blocks at one eighth of the shared generator amplitude, fades an early stop and pads short buffers with silence. The mock consumer models two 480-frame buffers and the upper-halfword placement of 16-bit samples. The mock does no register I/O.

The [WAV reader](../board/src/wav.rs) accepts bounded 48 kHz stereo PCM16 files through a read-only file interface. It has no filesystem or card driver. The [integration test](../board/tests/wav_to_pcm.rs) supplies short reads across sector boundaries and checks final-buffer padding and underrun silence. The test bypasses gain control and is for a mock sink only.

Run `cargo test --locked -p echolab-board` and `cargo check --locked -p echolab-board --lib --target thumbv7m-none-eabi`. Neither module is enabled in the menu diagnostic. Before integration the expanded buffers need dedicated RAM outside the 4 KiB menu stack.
