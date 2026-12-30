# Player idle and shutdown

The player accepts an explicit shutdown command over USB Control. It stops local playback, retires storage and sends the OLED standby command. [Power](../../board/src/power.rs) enforces the order. The player keeps USB Control available for status after quiescence.

USB Control shutdown preserves the inherited rail hold. Wheel shutdown, idle timeout and sustained low battery request [experimental cutoff](../development/059-power.md#battery-cutoff) with USB absent. Charger configuration stays unchanged. The [wheel gestures and low-battery trigger](../development/059-power.md) use the same checked shutdown steps. The offline dimming policy remains model-only. See [verification](../verification/power.md) for reproduction and evidence limits.

## Power sprint

The [offline combined test](../../board/tests/power_cycle.rs) exercises the policy with a synthetic clock, mock codec and mock DMA.

| Decision | Current policy | Evidence needed on the player |
|---|---|---|
| [CPU wait](idle.md) | Service the earliest deadline. Keep the [400 µs polling fallback](controls.md#polling-budget-under-load) until capture is proven. | Verify wake latency, edge retention, a monotonic timebase and watchdog margins. |
| [OLED](display-power.md) | Leave the display lit by default. Suppress duplicate frames and retry failed transfers. | Compare panel current at each brightness and verify wake ordering. |
| [Audio](audio-power.md) | Prime with silence, mute before draining and bound the wait for completion. | Measure mute, gain and output transients on a test load. |
| [Clock changes](clocks.md) | Keep clocks stable during active transfers. Require qualified changes in both directions. | Verify clock readback, service timing and recovery under load. |
| [Battery comparison](../history/power-bench.md) | Compare matched trials on the same player. Keep synthetic examples separate. | Confirm battery monitoring, shutdown and equivalent output first. |

Reproduce from the workspace root with no player connected.

```sh
cargo test --locked -p opendac-board
cargo test --locked -p opendac-board --test wheel_power -- --nocapture
```

For a first hardware comparison, keep the same lit OLED frame and workload on both builds and change only the idle strategy. Check that detents, hold timing and recovery still work. Then isolate display and playback changes in separate trials. A lower modeled poll count alone establishes no battery gain.

## Offline event loop contract

For example, `Power::new(now_us, 10_000, 300_000)` dims after 10 seconds without input and begins shutdown after five idle minutes on battery. These are example policy choices. Zero disables either timer independently. The shared UI still owns blanking (off by default, or 15/30/60 seconds).

1. Use monotonic microseconds including sleep. Advance `Ui::tick` by the difference between successive whole millisecond timestamps. Retain [Controls](controls.md) and the startup release gates. Route each decoded event through `power.input(now_us, &mut ui, event)` once, including any translated rocker events. A dim screen brightens and acts on input. A blank screen lets the UI consume its first event. A raw edge, alarm or zero detents cannot wake the UI by itself.
2. Call `power.update(now_us, supply, busy)` at startup and on each pass **after** input, before committing new work. Input at an idle deadline restarts the timer. Treat playback, queued audio, export and active I/O as busy. Busy, USB and unknown supply discard elapsed inactivity. A fresh interval begins when idle on battery again. Dimming and UI blanking still run during playback.
3. In the mock, pass a fresh synthetic channel 0 count only once. `None` preserves the count of low samples. A recovered or invalid sample (>1023), unknown supply or USB clears it. The 21st successive low triggers shutdown even during playback. This models one stock branch with added supply and validity guards. It cannot protect a real battery against stale data, voltage sag or loss of sampling.
4. While running, use `display` for brightness intent and redraw on changes. Merge `next_alarm_us` (UI feedback, blanking, dim and inactivity) with independent audio, storage, battery sampling and any verified watchdog service deadline. Pass the earliest to `Controls::next_alarm_us`. Poll mode retains its 400 µs cap. Edges alone require proven capture, wake latency, an advancing clock and an atomic pending-work check before waiting. The current masked-interrupt menu cannot simply switch to WFI.

## Player shutdown over USB Control

Use a version 1 unnumbered 64-byte HID feature report. Bytes 0–3 are version `01`, opcode `1c` and the little-endian sequence. A status request uses selector `00` at byte 4 and zero padding. A confirmed shutdown uses selector `01` at byte 4, ASCII `PWR1` at bytes 5–8 and zero padding. The host must make confirmation explicit. A physical gesture or a USB DAC/File report cannot request shutdown.

The reply uses opcode `9c`, echoes the sequence and contains ASCII `PWR1` at bytes 4–7. Byte 8 reports the stage in the table. Byte 9 is 1 if verification failed and the player is blocked there. Bytes 10–63 are zero. Poll status until the player reaches stage 4 or reports a blocked step. A duplicate confirmed request reports the current state.

| Stage | Meaning |
|---|---|
| 0 | Running |
| 1 | SilenceAudio. Stop audio production and let the active native owner unwind. Require both session-owner release and the native audio MMIO idle guard before advancing. |
| 2 | FinishStorage. Require session retirement with checked SD shutdown when a local mount is owned. A pending read may be canceled by SDMMC reset. The Control path is read-only. |
| 3 | BlankDisplay. Send the OLED standby command and require address and data ACKs and bus release. |
| 4 | Quiesced until reset. |

After stage 4 completes without a blocked step and before battery latch release, the physical wheel can request a normal ROM restart while USB power is present. Release the wheel for at least 10 ms, then hold it continuously for three seconds. USB loss disarms the gesture until another release. This path leaves the Loader request flag untouched. On one HW 1.0.0 Nano, [the operator confirmed Home and macOS saw fresh enumeration](../verification/v060-installed.md#internal-settings-and-restart). The exact hold threshold was not measured.

The player rejects new USB work as soon as it accepts the command, including input, loader return and personality changes. The shutdown gate runs before normal media polls. During a panel transfer, later callbacks service USB without sampling input. The native loop services USB before end-of-track decisions so an accepted shutdown suppresses auto-advance. Audio retirement precedes any storage retirement performed by the native owner. If the native owner retains audio resources or the MMIO idle guard fails, the power state stays at SilenceAudio. A retained storage owner blocks FinishStorage. A failed storage retirement or panel transfer stays at its respective stage. A blocked shutdown leaves the firmware servicing USB Control and preserves the latch until reset. A stopped OLED transfer may leave prior pixels visible.

## Peripheral wait bounds

- **SARADC.** Menu sampling allows 8,192 status checks with one idle retry, then clears converter control. Three timed-out conversions inhibit further menu sampling. Playback checks once per control tick, retries once and cancels the outstanding conversion on exit.
- **SDMMC.** The controller bounds bootstrap and reset waits by poll budgets and ordinary commands, data and busy waits by elapsed time and caller poll budgets. A streaming data slice yields after 90 µs or 512 polls. Checked retirement uses at most 1,024 polls for reset propagation and verifies reset and the card clock gate. Local reads require no writeback.
- **Codec I²C.** Software clock stretching allows up to 1,024 pad samples per clock rise. Checked codec teardown uses finite guard delays and transaction counts. An I²C timeout takes the normal fault and isolation path.
- **USB.** Core initialization allows 10,000 register checks per wait. FIFO flush and endpoint stop waits cap each check at 128 polls. Failed Control reset or EP0 flush withdraws the interface. EP0 services at most 12 RX statuses per foreground turn or one during native playback. A missing host returns control to the scheduler. DAC streaming stops after 100 ms without a new packet, with a 100,000-callback cap if the clock stalls. The 250 ms personality disconnect interval also has a finite poll cap.
- **OLED.** The software bus checks SCL after fixed edge spacing and fails immediately on low SCL or NACK, attempting STOP. The native frame tail is bounded by the number of bytes in a four-page refresh. Shutdown standby is a single addressed command with checked STOP.

These bounds assume individual MMIO accesses return. Poll counts do not specify a calibrated elapsed limit on the device.

## RKNanoD watchdog policy

**Bench and Virtual Nano.** Leave watchdog setup and servicing unchanged from loader handoff. The player does not arm, kick or disable the watchdog. Preserve fault and blocked states for inspection. Verify the inherited watchdog state independently before relying on long physical bench runs.

**Standalone battery.** Keep autonomous watchdog operation gated on hardware qualification. Before enabling it, verify PCLK across clock profiles, the inherited WDT state, IRQ delivery, reset destination and repeated reset recovery, including behavior on low supply and when the player is quiesced. Tie any future feed to foreground progress through the current owner state. Verify margins across the longest storage, codec and shutdown operations. A stalled or failed owner must never look healthy merely because USB is still answering. The watchdog is a recovery policy and cannot substitute for a qualified battery cutoff.

## Installed 1.6.0 trace

Thumb inspection and isolated RAM replay of the [verified installed slot](../history/image.md#read-only-installed-reference), SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. Hex offsets below are within M0 unless marked. The flag helpers at +1b120, +1b13c, +1b162 and +1b180 set, consume, clear and test bits at 0x0300dbd8. Flag numbers and interrupt vectors occupy separate namespaces.

### Idle and watchdog

- +1925e records a timestamp and clears flag 0x18. +192a0 uses settings +0x18 and +0x242 to index halfword tables at 0x03005b04 and 0x03005b12. +192e8–192f6 compares elapsed counts against 100 times their sum. The guarded path at +19312 calls [display standby](../hardware/panel-startup.md#why-wake-differs), then can set flag 0x18. At +1a24c–1a264 that flag and absence of 0x03013380 from a linked list (+9a94) allow a call to +9ae0, **WFI**. This establishes a conditional interrupt wait. Deep sleep, clock retention and wake sources remain unresolved ([RKNanoD TRM §5.6](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=112)).
- +1641e calls +159a0, registering Thumb handler 0x03065993 for vector 0x18 (IRQ 8). It requests clock 0x8f, pulses reset index 0x1f, stores 0x16 and 0x0d to WDT control and range at 0x40120000/+4, restarts via 0x76 at +0xc, enables the interrupt and sets control bit 0. +158dc is the restart helper, called e.g. at +1a194 and +14144. [TRM ch. 20](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=326) gives range 13 a reload of 0x1fffffff, clocked by PCLK. Response bit 1 selects interrupt then reset on another uncleared expiry. +15992 logs, calls +50b6(0) to select boot ROM at zero (GRF_INTER_CON0 bit 8) and spins. Actual PCLK, loader watchdog state and reset outcome are unknown.
- A separate path at M9+4c0–4cc stores 0xffff18af at PMU_SYS_REG3 then 0x05fa0007 to AIRCR (system reset request bit set). +4da2 is a store helper for CRU+0xf4, whose global reset key is 0xfdb9 ([TRM §3](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=54)). The helper alone does not prove a keyed call. Neither observation establishes how forced restart works or guarantees loader recovery.

### Battery, USB and power hold

- Startup has a separate threshold. M1+e18 calls M1+0, which selects SARADC channel 0, repeats the conversion loop 18 times and stores the latest scaled result. M1+74–9e checks B-valid and a strict lower bound of 3400. With USB absent and a lower reading it delays, calls +15aba(0) and spins. This early exit is outside the player model.
- +1a1ee tests channel 0 readiness (+15456). +13f98 reads its cached halfword (+1546c), computes `floor(raw × 5000 / 1024)` and stores it at 0x0300d154. When +13e3c returns zero, +1400a–14036 counts values below 3450 (raw ≤706), resets the count at or above 3450 and raises flag 0x1e once past 20 with its latch clear. The two five-entry tables at slot 0x2ce48 start at 0x030057d8. Their ranges support a millivolt interpretation. Divider, reference, calibration and sample cadence remain unverified.
- +5590 reads USB B-valid (0x500100e8 bit 1). The USB path at +199ba and +19a24–19a8e can set flag 0x24 after a delay. With that flag set, +13e3c can drive GPIO0.19 based on whether the scaled value is within 3500–4000 and the ID byte differs from 0xff. +13eb0 calls +13d96, which on a timed check takes **GPIO2.3 high or scaled value >4200** to the `ChargeFullCheck` log and sets 0x0300d028. This suggests a status input. Charger enable, termination, actual current and USB survival with GPIO2.6 low remain unknown.
- +1a1fa–1a21c consumes flag 0x1e and sets 0x19 and 0x1b if B-valid is clear. +1a1e6 can call +19e0a on a subsequent pass. That path accepts flag 0x1b or consumed 0x1d. Unless flag 0x1b4 bypasses the check, +19efe branches on B-valid. USB present can dispatch 0x0c at +19f86 and return. USB absent leads to settings save (+19fa6) then powerdown (+19faa). There is another save/powerdown pair at +199f8/+199fc.
- GPIO2.6 is driven high at +5236. After the powerdown log, +14156 calls display standby. +1415e masks IRQ 8 via +1597c, then +14162 calls +15936 to clear WDT enable and gate PCLK_WDT (CRU+0xa0 bit 15). After further work and a delay argument of 1000, +14174 calls +15aba(0) to drive **GPIO2.6 low**. +14178 waits while GPIO2.5 reads high, then spins. Strong hold candidate, no proof of rail collapse. Copying just that GPIO operation would bypass the preceding teardown.

## Reproduce offline

Run the Rust host tests from the workspace root. The stock disassembly and emulated sample routine below were reproduced with the retired Python/Unicorn analysis tooling, which is no longer in the tree. No device access is required.

```sh
cargo test --offline --locked -p opendac-board --lib power::
cargo check --offline --locked -p opendac-board --lib --target thumbv7m-none-eabi
```

### Battery replay result

**Historical analysis result (Python/Unicorn tooling removed in v0.3.0).** With flag 0x24 clear, 20 samples at 706 gave 3447 and no trip. A single 707 gave 3452 and reset the counter. The next 21 lows set bit 30. Substituting B-valid 0 and 1 at the consumer produced 0x0a000000 and 0 respectively. After the latter, recovery and another 21 lows left the latch at 0x0300d15a set without reissuing bit 30. The Rust model deliberately restarts its low count after USB and does not model that one-shot suppression.


**Next test.** Trace other stores to 0x0300d15a and replay an unplug transition after the suppressed trip. Check whether the stock unplug path clears that latch, issues a separate shutdown request or leaves low detection inhibited. Keep peripheral helpers stubbed. Physical pin roles and safe cutoff still require independent electrical evidence.
