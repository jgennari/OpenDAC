# Echo Nano 1.6.0 external audio GPIO sequence

Stock drives **GPIO2.2 low at application entry**, raises it before the first attempted DAC write, and lowers it before dropping the system power-hold candidate. **GPIO1.4 starts low and rises between the first DAC write attempt and the main initialization transcript.** GPIO2.2 is a supply-enable or reset-release candidate. GPIO1.4 is a candidate for an external mute or enable, but its wiring and active polarity are unverified. The observed digital mute is a separate DAC register operation. See [audio hardware](audio-hardware.md) and [codec control](codec.md).

## Register evidence

M0+4df8 chooses mux function 0 with a high-half write mask. M0+8f88 sets the direction bit at bank base +4, and M0+8fc2 updates the output latch at bank base +0. The code table at M0+22f68 gives GPIO1 base `0x40170000` and GPIO2 base `0x50030000`. Each GPIO operation below selects mux, sets output direction, then writes the latch unless specified. During that order the previous latch value could briefly reach the pad.

| Pin | Mux address and value for GPIO | Direction and latch bit |
|---|---|---:|
| GPIO1.4 | `0x50010020 ← 0x03000000` | 4 |
| GPIO2.2 | `0x50010040 ← 0x00300000` | 2 |
| GPIO2.6 | `0x50010040 ← 0x30000000` | 6 |

## Sequence in stock

Offsets are hexadecimal and relative to each module's code start. Delay arguments are decimal.

| Path | Ordered operations and evidence |
|---|---|
| Application entry | M0+161a6 configures GPIO2.2 and writes low at +161c6, before the interrupt mask call at +16224. M1+e04 → M0+51c0 drives GPIO2.6 high at +5236, then GPIO1.4 low at +54e4 and GPIO2.2 low at +5502. M0+1632a writes GPIO2.2 low again on the later startup path. |
| Conditional audio init | M33+237e–2386 and M11+682–696 test byte `0x0300d0cc` and set it to 1 on the zero path. They drive GPIO1.4 low (M33+23a4 / M11+6b2) and GPIO2.2 high (+23c2 / +6d0). They call M0+19238 with 2, 1 and 8, service the watchdog via M0+158dc, then call M0+4162 (+23dc / +6ea). If the byte is already nonzero, these paths skip this initial low/high sequence and the call to M0+4162. |
| First DAC access and clocks | M0+4174 attempts `0x0b0000 = 0x1f`, +417a delays with 80, +4198 writes GPIO1.4 high, +419c runs the main codec transcript, and +41be writes GPIO1.4 high again. There is no explicit delay call between +4198 and +419c. M11+708 repeats the high write before the brief 48 kHz TX interval and +77e repeats it after stream-rate setup. M33+11d0 configures I²S for the stream and +11ee also writes GPIO1.4 high. |
| Digital mute and TX stop | On the M33+1cf4 path with stream state zero and a nonzero argument, +1d20 calls M0+15794(0), preceded by a duplicate call at +1d1a if flag 0x13 is clear. The level helper attempts `0xff` to both `0x090001` and `0x090002`. After bounded polling, +1d4c calls M0+6880(1,4) to clear I²S1 TX start (bit 0 at `0x4003001c`), then +1d54 calls M0+4d1c(4,1). The latter writes `0x00100010` to `0x401800c0`, asserting the SoC I²S1 software reset (local TRM §3, bit 4). M11+786 calls +4d1c(4,0), clearing that bit. M11+800 and +abe restore the saved digital level after starting TX. The I²S reset writes leave the external GPIO latch alone. |
| Overlay teardown | M33+2f80 clears a word, then returns early if halfword `0x0300d85c` is zero. Otherwise +2f9a calls M0+3e5e only if `0x0300d0cc` is zero. The helper attempts `0x0f0010=00`, `0x020000=10`, `0x0f0000=ff`, `0x020000=40`. After intervening calls, +2fb6 rereads the byte and +2fd4 writes GPIO2.2 low only if it is zero. This span has no GPIO1.4 write or verified codec power-down readback. |
| USB-related transition | M0+199b2 starts with the USB B-valid check. On the branch through +19ac4, +19ae8 clears `0x0300d0cc`, then +19b0c drives GPIO1.4 low and +19b2a drives GPIO2.2 low. There is no explicit delay between the two pin sequences. |
| System shutdown | M0+199fc and +19faa call M0+140c0 after saving settings. At +1411c GPIO2.2 goes low. The following call to M0+1563c immediately returns. No GPIO1.4 write or explicit DAC mute appears in +140c0–14188. Later +1415a reasserts GPIO2.6 high via +521c, +1415e/+14162 disable the watchdog path, +1416e delays with 1000, and +14174 → +15aba(0) writes GPIO2.6 low at +15aec. GPIO2.6 is a system hold candidate. See [battery and power hold](power.md#battery-usb-and-power-hold). |

GPIO2.2 also goes high at M13+6c, M28+11d6/+12f0 and M60+caa, and low at M5+130 and M22+500/+612. These direct-call sites show that GPIO2.2 varies across overlays. A scan for immediate branches to the GPIO latch helper does not cover indirect calls or inlined MMIO.

## Remaining hardware uncertainty

The order makes a direct active-low DAC reset on GPIO1.4 difficult to reconcile with the first I²C attempt. The writer can return a transfer failure, and M0+4174–4198 proceeds without testing it. The static trace cannot establish acknowledgement. GPIO2.2 is high throughout that attempt. The stock code alone cannot distinguish supply switching, reset, external muting or combined circuitry, or establish analog silence during TX stop and shutdown. The delay at M0+19238 starts with the 32-bit product of its argument and `floor(word[0x03007cd8] / 3000)`. Elapsed time and pad transitions remain unmeasured.

## Reproduce offline

The installed slot matched SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. The [prior comparison](audio-hardware.md#evidence-and-reproduction) found M0, M11 and M33 byte-identical to the retail 1.6.0 code ranges. Use the local slot backup and Capstone in `target/ref`. All disassembly ranges have exclusive ends. The trace uses static inspection only.

```sh
PYTHONPATH=target/ref:board/research python3 -B - <<'PY'
from hashlib import sha256
from pathlib import Path
from board_map import disassemble

backup = Path(Path("target/usb/backup-path").read_text().strip())
slot = (backup / "slot-0.bin").read_bytes()
assert sha256(slot).hexdigest() == "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"
for span in """
0:4df8:4e28 0:8f88:8fe2 0:161a6:16228 1:e02:e08 0:51c0:5582 0:16310:1632e
33:234a:2414 11:660:78a 0:4162:41c2 33:11be:11f2 0:158dc:158e6 0:19238:1924c
33:1cf4:1d58 0:15794:1580c 0:4d1c:4d44 0:6880:68b4 11:7ec:804 11:ab2:ac2 33:2f80:2fd8 0:3e5e:3e86
0:199b2:19a00 0:19ac4:19b2e 0:19fa4:19fae 0:140c0:14188 0:1563c:1563e 0:15aba:15af0
5:116:134 13:54:70 22:4e6:504 22:608:616 28:11bc:11da 28:12d6:12f4 60:c90:cae
""".split():
    disassemble(slot, span)
PY
```
