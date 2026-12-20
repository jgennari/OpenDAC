# Silent rocker and Play diagnostic

> The probe and rocker commands below were used for earlier hardware evidence. The standalone diagnostic builds have been retired. [Active builds](build-map.md)

The `rocker` feature adds channel 1 to the [bench-tested wheel menu](menu.md). It retains the rotated display, two edges per detent, wheel click, hold for Back, and GPIO2.1 Play. The default menu has no ADC accesses. No audio, storage, USB or power management starts.

**Hardware 1.0.0 bench result.** With rocker image `7acc66403fc85d04ba093828f947a92a6bab871dc8904044c9701c06ea1fd066`, wheel navigation and Back worked. Play worked on Music. Neither rocker end moved the selection, even with a long press and release. The later raw test identified each control independently.

## Raw input test

Run `PYTHON=target/board-venv/bin/python ./scripts/probe.sh` for offline verification. The separate `probe` image shares ADC setup with `rocker` and bypasses the menu, key decoder and Play interlock. With wheel left and buttons up, record readings at rest, then hold each end and Play separately for two seconds. ADC1 is a decimal count, GPIO2 shows the low 16 bits in hex and PLAY shows the electrical level of bit 1. A zero means low. The display samples a snapshot every nominal 150 ms and can miss short taps.

TIMEOUT shows the last ADC control byte in decimal. After a latched timeout, GPIO updates continue and ADC polling stops until reboot. The first hardware probe (`23fca7a2f24a533bcd9103cba9a86fbc2359b7939a2294345b133537cfa16f71`) can miss a timeout between refreshes. The follow-up verifier also exercises a timeout after a successful reading.

The first probe showed **TIMEOUT CTRL 41** on hardware. GPIO2 read `3F4B` at rest and changed during wheel movement. Neither held rocker end changed the displayed GPIO2 bits. Physical Play took GPIO2.1 from 1 to 0. Decimal 41 is `0x29` (channel 1, power and interrupt enable, completion clear). This rules out decoding that sample. It cannot distinguish a short polling window from a clock or start issue. The second probe (`faef08fe0a1c46897d9864c181c3876502bbbf3be95c4172a1bedac65a2c2f88`) allowed 8192 polls with the same control writes and also showed TIMEOUT CTRL 41. Emulation checks completion after 600 polls, later failure and permanent timeout.

The third probe keeps the same 8192-poll budget. After 1024 unsuccessful polls it checks for CTRL `0x29` and idle STAS before writing `0x39` once to request conversion explicitly. It then waits up to 7168 more polls. The emulator checks both idle retry and busy continuation. A displayed 57 (`0x39`) would mean SOC was still asserted at timeout. A displayed 41 alone cannot establish whether SOC was issued.

**Measured on the third probe** (`a6a11213acbf460e2452269fdcf06991e09be33e9262302ca4176022001e670e`), wheel left and buttons up. ADC1 read 1023 at rest, 121 holding left and 0 holding right. Play left ADC1 unchanged. GPIO2 read `FF4B` at rest. These samples confirm the mapping on this unit. Band edges still come from stock. The rocker menu now shares the third probe’s conversion sequence and uses only GPIO2.1 for Play.

## Corrected menu on hardware

The silent rocker build at `ec8eb1b` passed on HW 1.0.0 under USB power. On Home, right advanced from Sine Tone to Note to Hz and left returned to Sine Tone. In the tone editor the same pair changed 440 Hz to 1,000 Hz and back. Holding the wheel returned home. Rapid alternating navigation also passed the owner’s manual check. These are on-screen settings only.

Full readback matched the primary image SHA-256 `57ac92d2163a6150bf1500f4c49a6fe65a77e65c6d9b518113fe0608bff85a26` and the untouched secondary [stock backup](recovery.md).

## Timing regression

On `c8e6e73` the owner reported responsive navigation but neither rocker end worked. Correcting the SysTick scale from 96 to 48 cycles per microsecond also changed the nominal rocker interval from 480,000 to 240,000 cycles. A single conversion timeout could previously disable the rocker for the rest of the boot. The failed build had no timeout indicator, so the cause remains unconfirmed.

The revised menu retains the 48 MHz wheel and hold timing and restores 480,000 cycles between rocker scans. A timeout cancels any pending gesture and requires a fresh stable release. The menu waits 50 ms before another attempt. A good conversion resets the failure count. After three consecutive timeouts it stops ADC access until reboot and overlays `ADC!` on the next visible redraw. Turn the wheel once to check the top right if the rocker stops responding.

On the next USB bench run the owner confirmed responsive navigation and working rocker input with `cd2749f` (primary SHA-256 `c4335d36d81d555844c8449cdf4a013e95e1672e4b7e506f85e02766a51ca0b1`). Sampling and retry behavior changed together, so this test does not isolate the cause.

## Menu test

**Visible check for Play.** With the wheel left and buttons up, start on Sine Tone. Use the wheel to highlight Music. Release Play there and look for **MUSIC / NO LIBRARY**. Hold the wheel for Back. On a tone page, Play can leave the same pixels on screen because the playback request has no audio backend. The first input on a sleeping screen only wakes it.

| Channel 1 count | Stock main mask | Diagnostic action on release |
|---|---|---|
| 0–69 | `08` | Next, expected right end (Loader), down on Home |
| 70–183 | `04` | Previous, expected left end, up on Home |
| 200–319 | `40` | Ignored, stock analog alias |
| 1020–1023 | zero, reset minimum | Full release |
| Remaining counts | Other keys, gaps or partial release | No action |

[Ui::rocker_event](../src/ui/mod.rs) translates Next and Previous on Home and preserves contextual actions elsewhere. For example, in Sine Tone the right end should move from 440 to 1,000 Hz and the left end back to 440 Hz. A single wheel step changes the fine setting by 1 Hz.

## Why these bands

I checked the installed 1.6.0 slot described in [recovery](recovery.md), SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. Module offsets below are hexadecimal. The [board map](board-map.md) explains the retail version and the two display profiles.

- M0+15e38–15ede checks GPIO2.5, GPIO2.1, then a fresh channel 1 sample. GPIO2.1 low and counts 200–319 both yield `40`. M6+990–9ec associates short release with OK. Calling this Play is a diagnostic assignment. The probe confirmed the physical Play switch pulls GPIO2.1 low. Play did not change ADC1 during the bench test.
- In the tested orientation, a down detent follows A,B = 00 → 01 → 11 or 11 → 10 → 00. M0+13206–1328c samples GPIO2.14 and .15 and increments the +2 counter on the A edge ending at A=B. M0+1328e–132d6 selects wheel bit `8000` for profile 1, `4000` for profile 0. The conditional wheel translation at M0+f6–136 maps these to short releases `40000008` and `40000004` respectively. The literals are at M0+3f8 and +3f4.
- M0+1397e–13982 and +13a00 route profile 0 to the `04`/`08` swap at +13aa0, while profile 1 keeps the ADC mask. Thus raw mask `08` agrees with the tested down detent in both mappings. The owner observed the **right** end moving down in stock and entering Loader, and the left moving up. This connects the stock translation to the observed order indirectly. No voltage measurement or Loader threshold establishes which end actually produces each count.

The [decoder](../board/src/adc.rs) requires three consecutive matching samples at least a nominal 10 ms apart for arming, press and release. A held Loader key cannot act until a stable full release and a new press. A stable gap or different key during a press cancels it. There is no autorepeat. Stock uses a running minimum and retains prior masks in gaps. Here the full-release threshold follows its minimum reset, and the stricter stable-band rule rejects ambiguous gestures. A low GPIO2.1 cancels and inhibits the ladder until the pin rises and idle is confirmed again. This gives Play priority over a simultaneous rocker press, but a permanently low pin would suppress all analog controls.

## Additional register accesses

The [target adapter](../board/src/bin/menu.rs) uses aligned volatile words with PRIMASK set throughout. No new GPIO writes, pin mux changes, reset pulses or NVIC setup. The existing GPIO0 display bus remains the only GPIO output. See the RKNanoD TRM [clock registers](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=32) (pp. 32–33, 37, 47), [reference](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=99) and [§§17.3–17.6](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=312).

M1+e14 calls M1+a30 before the stock battery routine at +e18. The diagnostic reproduces the following masked setup writes from +a4e–a74. The high half selects the low bits to modify.

| Address | Words in order | Evidence |
|---|---|---|
| `4018002c` | `00ff0017` | M0+488a divides 24 MHz by the requested 1 MHz, then subtracts one. CLKSEL6 divider 23. |
| `500100cc` | `000e0006`, `00700050`, `00010001` | M0+5100, +50f2, +510e set trim 3, VBG 5, REF_PD 1. |
| `40180080` | `04000000` | M0+4cac gate ID 0x0a clears GATE0 bit 10 for the SAR clock. |
| `401800a4` | `00080000` | Same helper with ID 0x93 clears GATE9 bit 3 for peripheral access. |

The TRM labels REF_PD=1 as reference power-down. That polarity looks surprising, but installed stock explicitly passes 1 here and again before enabling the clocks on resume (M0+152dc–152fe). Its suspend path passes 0 at +1526a. The diagnostic preserves the observed initialization values. The actual reference source and resulting levels need measurement. Clock gates and reference settings stay configured after a conversion or timeout.

For single samples, the diagnostic uses the TRM power-up start instead of the stock queue and ISR. M1+b6–be writes the initial channel OR `28` to CTRL, with channel 1 from M1+a48–a4c. Stock also uses explicit SOC bit 4 on an already powered ADC (M0+15386–1539e). M0+153dc–153f6 reads DATA and clears completion bit 6. M1+34–44 checks STAS bit 0 before reading DATA on the battery path.

1. Write zero to CTRL `400d0008` at setup and after each conversion. From this powered-down state write `29` for channel 1, peripheral interrupt enable and power up. The core never unmasks interrupts.
2. Require CTRL bit 6 set **and** STAS `400d0004` bit 0 clear. Idle alone can precede conversion start. Read only DATA `400d0000` bits 9–0 once.
3. Stop after at most 8192 CTRL polls including the idle retry described above. Clear CTRL even on failure. On timeout discard the conversion. The raw probe stops immediately and the menu follows the bounded retry policy above. Wheel and GPIO Play continue. This bound assumes the bus completes each access. It cannot recover from a bus fault, or prove the conversion timing on silicon.

## Reproduce offline

Use the [board environment](../board/README.md) from the repository root. The first command builds, emulates, packs and checks a local candidate. The second runs the baseline for comparison.

```sh
PYTHON=target/board-venv/bin/python ./scripts/rocker.sh
PYTHON=target/board-venv/bin/python ./board/menu/check.sh
cargo test --offline --locked -p echolab-board --lib --features rocker
cargo clippy --offline --locked -p echolab-board --lib --bin menu --tests --features rocker -- -D warnings
cargo clippy --offline --locked -p echolab-board --lib --bin menu --features rocker --target thumbv7m-none-eabi -- -D warnings
```

For ELF verification alone use `PYTHON=target/board-venv/bin/python ./board/menu/check.sh --rocker`. It builds both executables with `--features rocker`, release LTO and optimization level `s` under `target/rocker`. Use these settings to stay within 16 KiB. To repeat the verifier (historical source: `../board/menu/verify.py`) directly after the build, run

```sh
target/board-venv/bin/python -B board/menu/verify.py --rocker \
  target/rocker/thumbv7m-none-eabi/release/menu target/rocker/release/menu
```

The linked diagnostic used 11,304 bytes including vectors. Unicorn compared 18 OLED frames (315 transactions) with native rendering. The synthetic trace checks a held Loader key, rejected pulses, gaps, conflicting bands, wheel reversal during redraw, preset steps, overlapping keys and visible Music entry through GPIO Play. It delays completion and stopped status separately, injects upper DATA bits and checks write order and power-down. Two pairs of transient timeouts still produce all 18 expected frames. A permanently stuck converter produces three timeouts and seven matching frames including the failure overlay after the first wheel turn. Two NACK traces check bus release and the fault loop. SysTick advances by 400 µs per read in the model. Real timing still depends on the [menu clock assumption](menu.md#timing-and-display).

To repeat the local disassembly with the private backup pointer and Capstone already available, run

```sh
PYTHONPATH=target/ref:board/research target/board-venv/bin/python -B - <<'PY'
from hashlib import sha256
from pathlib import Path
from board_map import disassemble, report
slot = Path(Path("target/usb/backup-path").read_text().strip()) / "slot-0.bin"
image = slot.read_bytes()
assert sha256(image).hexdigest() == "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"
report(image)
for span in """1:e02:e1c 1:a30:a84 0:488a:48aa 0:4cac:4cdc 0:50f2:5118
0:15250:15270 0:152dc:15300 1:18:46 1:b6:c4 0:15386:153a2 0:153dc:153fa
0:15e38:15ee0 6:990:9f0 0:13206:132d8 0:f6:138 0:1397a:13984
0:13a00:13a02 0:13aa0:13abe""".split():
    disassemble(image, span)
PY
```
