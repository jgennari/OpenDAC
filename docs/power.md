# Player idle and shutdown

[Power](../board/src/power.rs) is an allocation-free, offline policy for a future player. **It stops at quiescence.** No register access, power cut, reset, watchdog service, charger control or changes to the [menu binary](menu.md). Display intentions do not establish actual panel current. No battery life or sleep measurements are available.

## Power sprint

The [combined test](../board/tests/power_cycle.rs) exercises the sequence below with a synthetic clock, mock codec and mock DMA. The silent hardware diagnostic still polls. No clock change or interrupt wait is enabled on the Nano.

| Decision | Current policy | Evidence needed on the player |
|---|---|---|
| [CPU wait](idle.md) | Service the earliest deadline. Keep the [400 µs polling fallback](controls.md#polling-budget-under-load) until capture is proven. | Verify wake latency, edge retention, a monotonic timebase and watchdog margins. |
| [OLED](display-power.md) | Leave the display lit by default. Suppress duplicate frames and retry failed transfers. | Compare panel current at each brightness and verify wake ordering. |
| [Audio](audio-power.md) | Prime with silence, mute before draining and bound the wait for completion. | Measure mute, gain and output transients on a test load. |
| [Clock changes](clocks.md) | Keep clocks stable during active transfers. Require qualified changes in both directions. | Verify clock readback, service timing and recovery under load. |
| [Battery comparison](power-bench.md) | Compare matched trials on the same player. Keep synthetic examples separate. | Confirm battery monitoring, shutdown and equivalent output first. |

Reproduce from the workspace root with no player connected.

```sh
cargo test --locked -p echolab-board
cargo test --locked -p echolab-board --test wheel_power -- --nocapture
python3 -B -m unittest discover -s scripts -p test_power_bench.py -v
```

For a first hardware comparison, keep the same lit OLED frame and workload on both builds and change only the idle strategy. Check that detents, hold timing and recovery still work. Then isolate display and playback changes in separate trials. A lower modeled poll count alone establishes no battery gain.

## Event loop contract

For example, `Power::new(now_us, 10_000, 300_000)` dims after 10 seconds without input and begins shutdown after five idle minutes on battery. These are example policy choices. Zero disables either timer independently. The shared UI still owns blanking (off by default, or 15/30/60 seconds).

1. Use monotonic microseconds including sleep. Advance `Ui::tick` by the difference between successive whole millisecond timestamps. Retain [Controls](controls.md) and the startup release gates. Route each decoded event through `power.input(now_us, &mut ui, event)` once, including any translated rocker events. A dim screen brightens and acts on input. A blank screen lets the UI consume its first event. A raw edge, alarm or zero detents cannot wake the UI by itself.
2. Call `power.update(now_us, supply, busy)` at startup and on each pass **after** input, before committing new work. Input at an idle deadline restarts the timer. Treat playback, queued audio, export and active I/O as busy. Busy, USB and unknown supply discard elapsed inactivity. A fresh interval begins when idle on battery again. Dimming and UI blanking still run during playback.
3. In the mock, pass a fresh synthetic channel 0 count only once. `None` preserves the count of low samples. A recovered or invalid sample (>1023), unknown supply or USB clears it. The 21st successive low triggers shutdown even during playback. This models one stock branch with added supply and validity guards. It cannot protect a real battery against stale data, voltage sag or loss of sampling.
4. While running, use `display` for brightness intent and redraw on changes. Merge `next_alarm_us` (UI feedback, blanking, dim and inactivity) with independent audio, storage, battery sampling and any verified watchdog service deadline. Pass the earliest to `Controls::next_alarm_us`. Poll mode retains its 400 µs cap. Edges alone require proven capture, wake latency, an advancing clock and an atomic pending-work check before waiting. The current masked-interrupt menu cannot simply switch to WFI.

### Deliberate shutdown

Only a separate confirmed command calls `request_shutdown()`. The 550 ms Back gesture, wake and a boot press never imply authorization. No physical long hold is assigned. See [power key evidence](board-map.md#power-click-and-side-controls). The model accepts an explicit request on any supply.

Once `State::Stopping` appears, reject new work, including any pending UI requests. Keep servicing outstanding operations. Acknowledge each step with `complete(step)` only on verified success. Wrong or duplicate completions return false. Missing confirmation, failure and elapsed time cannot advance the sequence. The first reason stays latched.

1. **SilenceAudio** — finish the fade, drain queued frames, verify mute and stop streaming. [Pipeline](../board/src/audio.rs) becoming inactive alone cannot confirm analog mute or DMA completion.
2. **FinishStorage** — finish transfers and confirm the medium idle, including any required flush. Avoid starting a settings save on a weak supply.
3. **BlankDisplay** — finish the final blank transfer. `State::Quiesced` is terminal even if USB appears or a button remains down. It proves only that the caller acknowledged the steps. There is no fallback timeout or instruction to release a latch.

This order is EchoLab policy. A real implementation still needs failure handling with bounded energy use and a verified USB/charging path.

## Installed 1.6.0 trace

Thumb inspection and isolated RAM replay of the [verified installed slot](image.md#read-only-installed-reference), SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. Hex offsets below are within M0 unless marked. The flag helpers at +1b120, +1b13c, +1b162 and +1b180 set, consume, clear and test bits at 0x0300dbd8. Flag numbers and interrupt vectors occupy separate namespaces.

### Idle and watchdog

- +1925e records a timestamp and clears flag 0x18. +192a0 uses settings +0x18 and +0x242 to index halfword tables at 0x03005b04 and 0x03005b12. +192e8–192f6 compares elapsed counts against 100 times their sum. The guarded path at +19312 calls [display standby](panel-startup.md#why-wake-differs), then can set flag 0x18. At +1a24c–1a264 that flag and absence of 0x03013380 from a linked list (+9a94) allow a call to +9ae0, **WFI**. This establishes a conditional interrupt wait. Deep sleep, clock retention and wake sources remain unresolved ([RKNanoD TRM §5.6](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=112)).
- +1641e calls +159a0, registering Thumb handler 0x03065993 for vector 0x18 (IRQ 8). It requests clock 0x8f, pulses reset index 0x1f, stores 0x16 and 0x0d to WDT control and range at 0x40120000/+4, restarts via 0x76 at +0xc, enables the interrupt and sets control bit 0. +158dc is the restart helper, called e.g. at +1a194 and +14144. [TRM ch. 20](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=326) gives range 13 a reload of 0x1fffffff, clocked by PCLK. Response bit 1 selects interrupt then reset on another uncleared expiry. +15992 logs, calls +50b6(0) to select boot ROM at zero (GRF_INTER_CON0 bit 8) and spins. Actual PCLK, loader watchdog state and reset outcome are unknown.
- A separate path at M9+4c0–4cc stores 0xffff18af at PMU_SYS_REG3 then 0x05fa0007 to AIRCR (system reset request bit set). +4da2 is a store helper for CRU+0xf4, whose global reset key is 0xfdb9 ([TRM §3](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=54)). The helper alone does not prove a keyed call. Neither observation establishes how forced restart works or guarantees loader recovery.

### Battery, USB and power hold

- Startup has a separate threshold. M1+e18 calls M1+0, which selects SARADC channel 0, repeats the conversion loop 18 times and stores the latest scaled result. M1+74–9e checks B-valid and a strict lower bound of 3400. With USB absent and a lower reading it delays, calls +15aba(0) and spins. This early exit is outside the player model.
- +1a1ee tests channel 0 readiness (+15456). +13f98 reads its cached halfword (+1546c), computes `floor(raw × 5000 / 1024)` and stores it at 0x0300d154. When +13e3c returns zero, +1400a–14036 counts values below 3450 (raw ≤706), resets the count at or above 3450 and raises flag 0x1e once past 20 with its latch clear. The two five-entry tables at slot 0x2ce48 start at 0x030057d8. Their ranges support a millivolt interpretation. Divider, reference, calibration and sample cadence remain unverified.
- +5590 reads USB B-valid (0x500100e8 bit 1). The USB path at +199ba and +19a24–19a8e can set flag 0x24 after a delay. With that flag set, +13e3c can drive GPIO0.19 based on whether the scaled value is within 3500–4000 and the ID byte differs from 0xff. +13eb0 calls +13d96, which on a timed check takes **GPIO2.3 high or scaled value >4200** to the `ChargeFullCheck` log and sets 0x0300d028. This suggests a status input. Charger enable, termination, actual current and USB survival with GPIO2.6 low remain unknown.
- +1a1fa–1a21c consumes flag 0x1e and sets 0x19 and 0x1b if B-valid is clear. +1a1e6 can call +19e0a on a subsequent pass. That path accepts flag 0x1b or consumed 0x1d. Unless flag 0x1b4 bypasses the check, +19efe branches on B-valid. USB present can dispatch 0x0c at +19f86 and return. USB absent leads to settings save (+19fa6) then powerdown (+19faa). There is another save/powerdown pair at +199f8/+199fc.
- GPIO2.6 is driven high at +5236. After the powerdown log, +14156 calls display standby. +1415e masks IRQ 8 via +1597c, then +14162 calls +15936 to clear WDT enable and gate PCLK_WDT (CRU+0xa0 bit 15). After further work and a delay argument of 1000, +14174 calls +15aba(0) to drive **GPIO2.6 low**. +14178 waits while GPIO2.5 reads high, then spins. Strong hold candidate, no proof of rail collapse. Copying just that GPIO operation would bypass the preceding teardown.

## Reproduce offline

Run from the checkout using the local backup pointer, the board Python environment with Unicorn 2.1.4, and Capstone 5 in target/ref. The first block checks the digest and disassembles selected ranges. The second runs only the sample routine and flag consumer in emulated RAM with no peripherals mapped. No device access.

```sh
PYTHONPATH=target/ref:board/research:board/image target/board-venv/bin/python -B - <<'PY'
from pathlib import Path
import struct
import board_map, nano
slot = (Path(Path("target/usb/backup-path").read_text().strip()) / "slot-0.bin").read_bytes()
print(nano.reference(slot))
print(struct.unpack_from("<10H", slot, 0x2ce48))
print(struct.unpack_from("<14H", slot, 0x2d174))
for span in """
1:e02:e20 1:0:a0 9a94:9aa8 9ae0:9ae8 1925e:1927c 192a0:19322 1a24c:1a26e
1641e:16422 15992:159ee 1a416:1a41a 158dc:158e6 15936:1594e 50b6:50ca
4cac:4d1c 4da2:4da8 9:4c0:4ce 521c:523a 15aba:15af0 15be6:15bee
140c0:14188 1597c:15986 96bc:96d4 1b120:1b19a 1a194:1a198 1a1d4:1a220
15456:15474 13d96:13e0c 13e3c:13eb8 13f98:1403a 5590:559a
199b2:19a92 19e0a:19e2c 19ef2:19fae 19fda:19ffa
""".split():
    board_map.disassemble(slot, span if span.count(":") == 2 else "0:" + span)
PY
cargo test --offline --locked -p echolab-board --lib power::
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```

### Battery replay result

Insert this block before the closing `PY` above. With flag 0x24 clear, 20 samples at 706 gave 3447 and no trip. A single 707 gave 3452 and reset the counter. The next 21 lows set bit 30. Substituting B-valid 0 and 1 at the consumer produced 0x0a000000 and 0 respectively. After the latter, recovery and another 21 lows left the latch at 0x0300d15a set without reissuing bit 30. The Rust model deliberately restarts its low count after USB and does not model that one-shot suppression.

```python
from unicorn import Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_MODE_MCLASS
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_SP, UC_ARM_REG_R0, UC_ARM_REG_PC

u = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
u.mem_map(0x03000000, 0x90000)
code, base, size, data, ram, n, *_ = board_map.module(slot, 0)
for source, dest, length in [(code, base, size), (data, ram, n)]:
    start = board_map.file_offset(slot, source)
    u.mem_write(dest, slot[start:start+length])

def run(start, stop):
    u.emu_start((base + start) | 1, base + stop, count=500)
    assert u.reg_read(UC_ARM_REG_PC) == base + stop

def word(addr):
    return int.from_bytes(u.mem_read(addr, 4), "little")

flags = 0x0300dbd8
def sample(raw):
    u.mem_write(0x03007c90, struct.pack("<H", raw))
    u.reg_write(UC_ARM_REG_SP, 0x03040000)
    u.reg_write(UC_ARM_REG_LR, (base - 0x100) | 1)
    run(0x13f98, -0x100)
    assert word(0x0300d154) == raw * 5000 // 1024

for i, raw in enumerate([706]*20 + [707] + [706]*21, 1):
    sample(raw)
    assert word(flags) == (1 << 30 if i == 42 else 0)
for usb in [0, 1]:
    u.mem_write(flags, struct.pack("<I", 1 << 30))
    run(0x1a1fa, 0x1a20e)
    u.reg_write(UC_ARM_REG_R0, usb)  # substitute the result of +5590
    run(0x1a212, 0x1a220)
    assert word(flags) == (0 if usb else 0x0a000000)
for raw in [707] + [706]*21:
    sample(raw)
assert word(flags) == 0 and word(0x0300d158) == 0x10015
print("battery replay passed")
```

**Next test.** Trace other stores to 0x0300d15a and replay an unplug transition after the suppressed trip. Check whether the stock unplug path clears that latch, issues a separate shutdown request or leaves low detection inhibited. Keep peripheral helpers stubbed. Physical pin roles and safe cutoff still require independent electrical evidence.
