# Echo Nano controls

The owner reports HW 1.0.0 and SW 1.6.0. [Controls](../../board/src/controls.rs) is a host-tested, allocation-free model. It accepts snapshots and returns UI events and alarm times. It does no register I/O and makes no changes to the player.

## What 1.6.0 tells us

I checked the [FiiO 1.6.0 archive](https://fiio-firmware.oss-us-west-1.aliyuncs.com/ECHO%20NANO/ECHO%20NANO%20V1.6.0.zip) linked from the [release thread](https://forum.fiio.com/note/showNoteContent.do?id=202605161533005115232). The extracted IMG matched the [recorded SHA-256](../history/standalone.md#direct-comparison-of-nano-releases). To reproduce the static observations, verify the IMG with `cargo run --offline --locked --quiet -p opendac-xtask -- recovery stock`, then disassemble module 0 as little-endian Thumb, starting at IMG file offset `0xf8c`, length 157,412 bytes, virtual base `0x03050000`. The addresses below are virtual. No firmware was run.

| Evidence in module 0 | Interpretation |
|---|---|
| `0x0306b396` passes vector number `0x23` and Thumb pointer `0x030660b1` to the registration function. At `0x0306b3ac` the setup path loads 400 and calls `0x03053a4e` with timer index zero. That function uses 24,000,000 and two factors of 1,000 in the count calculation. | Consistent with a 400 µs period, or 2,500 samples/s. Actual cadence and clock changes remain unmeasured. |
| The handler at `0x030660b0` branches to `0x030631dc`. Calls at `0x0306320a` and `0x03063214` pass bank 2 and bits 14 and 15 to `0x03058fe2`. The helper indexes the table at `0x03072f68` and reads offset `0x50`. | Bank 2 resolves to `0x50030000`, giving GPIO2 external port `0x50030050`. See [Rockchip RKNanoD TRM §19.3](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321) and [register definitions](../../board/src/registers.rs). |
| At `0x0306323c–0x0306328c`, a change on bit 14 with bit 15 stable increments one of two directional counters. The consumer at `0x0306328e` can swap the direction mapping. | Strong evidence for quadrature rotation. Two counted edges per electrical cycle do not establish how many edges correspond to one mechanical detent or which direction should advance. |

The [NaniteCFW power patch for 3.0.0](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/patches/power_idle.patch) supplied the lead. Its handler address differs and its proposed 1 ms polling interval has not been validated here.

**Wheel click and hold passed the [menu bench test](../history/menu.md#bench-calibration).** [FiiO’s quick-start guide, PDF pp. 2–3](https://fiio-instruction.fiio.net/%E5%BF%AB%E9%80%9F%E5%85%A5%E9%97%A8/2026/ECHO%20NANO.pdf#page=2) labels the top press as Power, the ring as Volume and the side Play/Pause key as confirmation and long-press return. It specifies a three-second power hold. The [FAQ](https://www.fiio.com/newsinfo/1132454.html) also describes a ten-second forced restart. Neither source establishes an independent wheel switch. A logical Back cannot cancel a hardware power hold. A future adapter should ignore a startup press until stable release.

## Rocker bench check

With wheel left and buttons above, the stock list moved up with the left end and down with the right. The right end also triggered Loader during forced restart. The [simulator](../../sim/README.md) follows the observed list order and assumes screen-relative navigation on rotation. The [rocker diagnostic](../history/adc.md#corrected-menu-on-hardware) passed list navigation and preset selection on hardware. ADC1 measured 1023 idle, 121 left and 0 right. Play pulled GPIO2.1 low and left ADC1 unchanged.

<a id="echolab-behavior"></a>

## OpenDAC behavior

- Supply normalized buttons (`true` means down) and use `Inputs::with_gpio2` with one coherent snapshot. The first sample seeds A/B. The [hardware menu](../history/menu.md) counts two edges per detent. In the default four-edge model a net cycle `00 → 01 → 11 → 10 → 00` yields `Rotate(1)`, reverse yields `Rotate(-1)`. Reversals unwind partial travel. A two-bit jump discards it. Validate direction, count per detent and fastest edge spacing against captures before relying on this mapping.
- Each button requires 10 ms stable on both edges, an initial tuning choice. A wheel release before 550 ms selects. At 550 ms Back fires once, matching the [simulator](../../sim/src/input.rs). Timing starts at the first sample of the confirmed press. Pending release pauses the hold decision so release debounce cannot turn a short click into Back. A completed detent during a press consumes the click and hold.
- Previous, Next and Play fire once on confirmed release. Simultaneous events arrive in rotation, wheel, Previous, Next, Play order. Forward each to `Ui::input`. Play wakes and pauses running audio, including while browsing. Other waking inputs only restore the display. Retain decoder state through sleep so releasing a waking hold cannot also select.

## Scheduling the board loop

1. Use a monotonic microsecond clock that advances during sleep. At each captured edge or alarm, advance `Ui::tick` by elapsed **whole milliseconds**, retaining the fractional remainder. For example, subtract successive `now_us / 1000` values. Rounding each 400 µs interval independently would freeze UI time.
2. Call `controls.sample(now_us, inputs, |event| ui.input(event))`. Process queued captures in timestamp order. Render only on UI events or visible timer changes. Keep audio service deadlines independent of display state.
3. Convert `ui.next_change_ms()` to an absolute alarm using `(now_us / 1000 + u64::from(ms)) * 1000` when present. Pass the earliest available UI, audio or other service alarm to `controls.next_alarm_us(now_us, wake, other_us)`. It also considers every pending debounce, hold and polling deadline.
4. Arm the returned absolute one-shot time. If already due, service immediately. Recheck pending work atomically before sleeping to avoid losing an intervening interrupt. With `None`, wait for an external interrupt alone. No busy loop is needed even when the display stays on.

Use **Wake::Poll** until capture is proven. It caps the interval at 400 µs even while blanked. **Wake::Edges** removes periodic input wakes only if all transitions can wake or be buffered, including during display transfers and sleep entry. An unchanging press needs a debounce alarm at 10 ms, [preview deadlines](../development/051-input.md) starting at 220 ms and a hold alarm at 550 ms. A release requires another 10 ms confirmation. Compare captured transitions, emitted counts, wake latency and idle current under identical workloads before enabling this mode. No power savings have been measured.

Run `cargo test --offline --locked -p opendac-board --lib controls` for synthetic traces, deadline checks and shared UI navigation.

## Polling budget under load

The [timing regression](../../board/tests/wheel_power.rs) drives the calibrated two-edge decoder for 12 detents in one direction, then 12 back. It compares every emitted step with the expected sequence. A final index alone would hide errors that cancel each other. Each case sweeps the first transition over one full polling period in 1 µs increments.

| Synthetic input | 400 µs polling | 1 ms polling |
|---|---:|---:|
| 3,333 µs between edges | 0/400 mismatches | 0/1,000 mismatches |
| 800 µs between edges | 0/400 mismatches | 1,000/1,000 mismatches |
| 3,333 µs between edges, one 6 ms service gap at 20 ms | 400/400 mismatches | 1,000/1,000 mismatches |

The slower input approximates the [NaniteCFW estimate](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/patches/power_idle.patch#L11-L14). The faster input and gap are stress cases. These counts describe fixed synthetic schedules, not measured wheel speeds or failure probabilities. Changing a periodic sampler from 400 µs to 1 ms would remove 1,500 scheduled polls per second. Actual wakeups depend on other deadlines.

Keep the 400 µs fallback. Before reducing it, capture the shortest edge spacing during fast scrolling and the longest interval between samples during OLED transfers, SD access and audio refill. If the latter can exceed the former, preserve edges during those operations or shorten their blocking sections.

Run the sweep with `cargo test --locked -p opendac-board --test wheel_power -- --nocapture`.
