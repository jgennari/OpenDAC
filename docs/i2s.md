# I²S1 TX · offline model and stock 1.6.0 evidence

**480 stereo frames occupy 960 DMA transfers and 3,840 bytes.** At 48 kHz this covers 10 ms. Stock's direct-block path fits that count. The [model](../board/src/i2s.rs) uses this interval by design. Stock can use other lengths and rates.

`Tx::new(dma, &mut buffers)` borrows caller-owned storage for two slot blocks and one PCM block. The [card proof](../board/README.md#from-the-menu-to-the-audio-buffer) places these 9,600 bytes in a separate emulator RAM region.

## Reproduce locally

Static Thumb analysis of slot 0, using the [recorded digest](recovery.md) and local RKNanoD TRM text. The following uses the module parser directly because the retail image checker expects a different container. Offsets below are hex relative to each module's code base. M0 starts at file 0xf8c, VA 0x03050000. M33 starts at file 0x77d5c, VA 0x03080440.

```sh
PYTHONPATH=target/ref:board/research target/board-venv/bin/python -B - <<'PY'
from pathlib import Path
import hashlib, struct, board_map as m
slot = Path(Path("target/usb/backup-path").read_text().strip()) / "slot-0.bin"
s = slot.read_bytes()
assert hashlib.sha256(s).hexdigest() == "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"
_, _, _, load, ram, *_ = m.module(s, 0)
off = m.file_offset(s, load) + 0x03005b2c - ram
print(hex(off), [hex(x) for x in struct.unpack_from("<3I", s, off)])
for span in """
33:1106:1134 33:116a:1248 0:194e8:19520 0:198be:19952
0:1c2c4:1c39a 0:9b62:9ce4 0:67ce:684c
0:1c4a8:1c506 0:194a6:194e8 33:1cf4:1d60
0:9b50:9b62 0:6880:68b4 0:4d1c:4d44
""".split():
    m.disassemble(s, span)
PY
rg -n 'BLOCK_TS|DEST_PER|HS_SEL_DST|i2s1_srst_sel|I2Sx_(DMACR|XFER|TXDR)' target/ref/trm.txt
```

## Count and destination

- M33+1106–1130 obtains buffer and length through 0x0300d7f4 and 0x0300d804 (state 0x0300d7e8 offsets +0xc and +0x1c). For width 16, M0+194fc–1951a doubles the count, walks that many halfwords backward, puts each in bits 31–16 of a separate word, zeros bits 15–0 and saves the doubled count. M33+11be–11d0 configures I²S with a stream rate. See [audio hardware](audio-hardware.md) for the explicit 48 kHz path and slot width.
- M33+1202–121c passes preferred channel 5, buffer, 0x40030024, count, configuration 0x03005b2c and Thumb callback 0x030694a7 to M0+1c2c4. M0+1990e–1993a also doubles a count before conditional submission. The separate shift loop at +198d8 is not the halfword expansion above.
- M0 initialized data starts at file 0x2b670 for RAM 0x03004000. At file 0x2d19c the first three words are 0x00909124, 0x00000840 and 0x00001007. M0+9b8e–9bb4 sets CTL bit 0 for a callback, unmasks transfer completion and saves the callback. +9bc8–9bde installs source, destination and the two CFG words in a channel window of stride 0x58 at DMAC1 0x60000000.
- TRM chapter 8, CTL low and CFG low/high, gives width fields 2/2, incrementing source, fixed destination, TT_FC 1 consistent with DMA-controlled memory to peripheral, hardware destination handshake and DEST_PER 2. Table 2-2 maps request 2 to I²S1 TX. Chapter 13's detailed TXDR offset +0x24 agrees with stock despite the summary discrepancy. CTL high BLOCK_TS[11:0] counts source beats. The stock stride computation at +9c06–9c18 independently gives four bytes per source beat.

## Direct block versus linked list

M0+1c2f0–1c330 checks CHENREG and can fall back to channels 0–4. +1c332–1c38a limits the rounded-up block count to 18 and passes a workspace at 0x0300bda0 + channel × 432. The error return is −1. This describes normal bounded lengths, without assuming stock checks integer overflow.

For counts up to 0xff8 (4,088), +9cb6–9cc2 installs CTL low, the unscaled count in CTL high and a null LLP. For longer transfers +9be8–9cb0 builds a finite list. Each entry has a **24-byte stride**.

| Offset | Observed content |
|---|---|
| +0 | Source base + index × 4,088 × 4 for this configuration |
| +4 | Fixed TXDR destination |
| +8 | Next entry, zero on the last |
| +0xc | CTL low with both LLP enable bits set |
| +0x10 | 4,088 transfers, patched to the remaining count on the last |
| +0x14 | No store observed in this builder |

The channel LLP points to entry zero. +9cc4–9cdc enables the controller and channel. M33+1244 subsequently calls M0+67ce(1,4), which sets transmit DMA enable and starts TX via XFER bit 0. No list or physical address is needed in the model.

## Completion and stop

M0+1c4a8 reads StatusTfr (+0x2e8), acknowledges the snapshot via ClearTfr (+0x338), clears each selected callback slot at 0x0300bd88 before calling it, then checks again. At +194a6, state +0x10 equal to one clears +0x14 and returns. Otherwise a nonzero halfword at +8 suppresses rearming. The remaining path resubmits from the shared fields and sets +0x10. This is conditional software rearming. DMA completion alone says nothing about the last sample leaving the FIFO.

M33+1cf4–1d5e calls the level routine M0+15794 with zero, sets state +8 to four and polls M0+9b50(5), which tests CHENREG bit 5. The loop allows up to 200 calls to +19238(1) with unknown elapsed time. Both timeout and idle lead to +6880(1,4) clearing XFER.TXS, then +4d1c(4,1) asserting I²S1 reset (CRU_SOFTRST0_CON bit 4), then clearing state +0x10 and +0x14. The stop poll uses channel 5 even though allocation allows fallback. This path does not establish cancellation of another channel, FIFO drain, error recovery or analog mute.

## Model contract

Call `start`, prime with `refill(|pcm| pipeline.fill(pcm))`, then call `service` to submit and poll. Two expanded buffers total 7,680 bytes including the outstanding block. Refill also uses 1,920 bytes of PCM scratch. Keep these off the 4 KiB menu stack. A full queue refuses work before advancing the producer. A short fill pads with zeros. An empty queue submits a whole zero block and reports underflow. This is a software policy, independent of the silicon underrun interrupt.

`stop` suppresses rearming and waits only for the outstanding mock block. Submit any desired [PCM fade](../board/src/audio.rs) before stopping. Each service call polls at most once. The caller can use `abort` on a stall. Submission or completion errors halt the mock and latch a fault until explicit abort. The mock owns one outstanding operation and assumes immediate cancellation on halt. No real timeout, IRQ, clock, analog output or recovery behavior is implied. The [hardware gates](audio-hardware.md#practical-acceptance-tests) remain open.

```sh
cargo test --offline --locked -p echolab-board --lib i2s
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```

## Internal transmit test

The jack detector reported [the same status with and without headphones](audio-bus.md#one-shot-load-tone). The separate `txproof` diagnostic tests the RKNanoD transmit path independently of the CS43131 load measurement engine. Run `PYTHON=target/board-venv/bin/python ./scripts/txproof.sh` offline with the board verifier dependencies installed.

The diagnostic checks the [Loader clock snapshot](audio-hardware.md#usb-handoff-on-hw-100), checks both possible I²S1 pin routes, and requires an idle controller. It leaves the audio pins disconnected and sends no DAC commands. It uses the existing 48 MHz SoC clock with a 32/125 fractional divider. With a further division by 4 and two 32-bit words per frame this predicts 48,000 stereo frames/s. This divider choice differs from the stock codec PLL path.

The CPU fills the FIFO with 16 frames of zeros, then supplies 480 frames of a 1 kHz sine followed by 16 zero frames. Both channels receive the same signed samples. The transfer uses polling with bounded waits. SysTick measures from transmit start to observed FIFO empty. At 48 MHz, 512 frames should take about 512,000 cycles. FIFO empty can precede the final bit leaving the shift register.

| Display | Interpretation |
| --- | --- |
| Cycle count | FIFO drained within 5% of the predicted interval. This tests relative timing only. |
| CLOCK / PIN MUX / BUSY | Unexpected boot clocks, routed pins or existing controller activity. |
| CONFIG / STALL / UNDERRUN | Setup failed, FIFO progress failed or the transmitter ran out of samples. |
| RATE / RESTORE | Timing outside the acceptance window or cleanup failed. |

Even a successful run leaves external clock accuracy, serial framing at the pins, DAC reception and headphone sound untested. Leave the headphone jack empty for this test.

### HW 1.0.0 result

On 2026-12-16 the owner reported **512,593 cycles** from `48bbd04` on USB power. This is 593 cycles (0.116%) above the 512,000-cycle prediction, within the 5% window. The numeric screen requires that the diagnostic finish without detecting an underrun and verify clock restoration. The measured interval includes software overhead and FIFO polling. The core and transmitter use the same clock source, so the difference is not a measurement of sample-rate error. The audio pins were disconnected.

The primary readback matched SHA-256 `7db73dadf7c1e1078e56f1beb73579c86602a7b2a3bf84c06e32a0cae4dd2360`. The secondary matched the stock 1.6.0 backup.

For the first routed test, keep manual mute asserted and the headphone stage powered down. Check the [CS43131 ASP receiver flags](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=135) for missing, early or late frame clocks during transmission. A full 32-word FIFO covers only about 333 µs at 48 kHz stereo. The existing software I²C register read takes longer than that. Keep TX serviced during status reads and distinguish intentional clock stops from errors during the burst. A clean status alone cannot validate sample values.

### Muted receiver diagnostic and early-frame control

Run `PYTHON=target/board-venv/bin/python ./scripts/rxproof.sh` for the offline check.
On hardware, leave the jack empty. The probe verifies manual mute, keeps PDN_HP
asserted, and routes BCLK, LRCK and PCM while the DAC uses its crystal.
It leaves the separate MCLK pin alone and services the FIFO during I²C reads.

Record all four hexadecimal bytes from clear-on-read interrupt status 2.
PRE precedes transmission, ON includes startup, RUN covers the next active
interval and END follows shutdown. In the [CS43131 register map](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=135),
`08` indicates missing LRCK, `10` early, `20` late, `40` a frame timing error
and `80` overflow.

On HW 1.0.0 the matched 64-clock probe at `e0fd6f4` returned
`00 00 00 00`. Both clocks stop together, so the missing-clock detector
has no SCLK edges to count. This result does not establish reception.

The early-frame diagnostic at `db9d639` deliberately expects an 80-clock frame (40 per phase)
while TX still sends 64 (32 per phase). Only the diagnostic overrides
ASP_LCHI and ASP_LCPR. Never use these overrides for playback.
Look for `10` (typically with `40`, giving `50`) in ON or RUN with PRE clear.
[Table 4-8](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=54)
explains why the first early event can latch once and leave RUN clear.
Four zeros remain inconclusive. Record any error label verbatim.
This test cannot establish sample correctness or analog output.

### HW 1.0.0 early-frame result

The owner reported `00 50 50 50` for `db9d639` (PRE, ON, RUN, END).
Compared with the matched probe, the appearance of both ASP_EARLY and
ASP_ERROR after TX starts is strong evidence that the DAC sees the bit and
frame clocks. The receiver expected a longer frame, so this was intentional.
The RUN read occurs before TX stops. END can therefore include an event
from the final active frames. The result cannot distinguish that from
status persisting after shutdown. It does not establish the absolute
sample rate, data-line integrity, or sound at the jack.

### Muted PCM diagnostic

The current `rxproof` uses the normal 64-clock frame again. Between ON and
RUN it queues 480 identical left/right sample pairs (ten 1 kHz cycles at
nominal 48 kHz, peak 2^20 in signed 32-bit slots) followed by at least 16
silent pairs. The transmitter stops after RUN. Manual mute stays asserted
and the headphone stage stays powered down. Leave the jack empty.

Expect `00 00 00 00` as in the matched zero-data test. The offline model
checks FIFO writes against a computed sine. The hardware screen can expose
transmitter faults and DAC frame errors but cannot verify the data pin,
analog waveform or output level.

### HW 1.0.0 muted PCM result

On 2026-12-16 the owner reported `00 00 00 00` (PRE, ON, RUN, END)
for `6eec930`. The primary readback matched SHA-256
`a3921dd64ddf25ca46752bb1d1dd4495a9272a474d3b0b0fef20ee9f85e1629e`.
The secondary matched stock 1.6.0. The diagnostic completed without a
detected TX underrun or DAC framing flag. The earlier `00 50 50 50` control
shows that the receiver responds to the deliberate timing mismatch.

The next analog check should measure startup and shutdown with mute held
before attempting a tone. The [jack observations](audio-bus.md#one-shot-load-tone)
cannot establish load presence. Keep the load-test guard intact.
