# Nano automatic and manual shutdown

With the screen awake, press and hold the wheel. Back still acts after 550 ms. Release before 1.5 seconds for normal controls. Turn the wheel to cancel a longer hold.

| Time since press | OLED | Action |
|---|---|---|
| 1.5 to under 3 seconds | SHUT DOWN | Release to cancel. Earlier navigation stays in effect. |
| 3 seconds | Shutdown requested | Release the wheel. USB power defers battery cutoff until unplugged. |

[Auto Power Off](059-settings.md) counts inactivity on battery while stopped or paused. Input resets the timer. Playback, active signal generation, USB power and File or DAC mode each clear the timer. A fresh interval starts when eligible again. The default is five minutes. The [display timeout](059-timeout.md) operates independently and defaults to Always On.

Eject every shared volume on the host first. A hold begun during sharing is ignored for power actions. Back can leave the File or DAC waiting screen before the power action. The [Control shutdown sequence](../firmware/power.md#player-shutdown-over-usb-control) checks audio stop, storage retirement and OLED standby in order. Only PWR1 Quiesced with the blocked byte clear confirms completion. A blank screen alone proves neither successful retirement nor loss of power.

## Battery cutoff

The [cutoff code](../../board/src/bin/player/device/cutoff.rs) runs only after successful shutdown from a wheel hold, idle timeout or low battery. Standalone USB Control Shutdown never arms it. PWR1 Quiesced confirms peripheral retirement only. The player waits for both USB B-valid and the power button to go low. It checks that GPIO2.6 is already a GPIO output latched high, masks IRQ 8, disables the watchdog if clocked and gates its clock. After one continuous second with USB absent and the button released, it rechecks the pin configuration and gate, then clears only latch bit 6. A mismatch sets the blocked flag. The delay is a bench choice informed by the [stock sequence](../firmware/power.md#battery-usb-and-power-hold). Stock passes 1000 to M0+19238 and polls the button after the drop. This build waits for release first.

On HW 1.0.0, keep the jack empty. Check the [Home badge](059-badge.md) and Auto Power Off over USB, unplug, observe battery status and shut down with the wheel. Release when the screen blanks. Wait five seconds, then try a short click. If still dark, hold the wheel for three seconds and release. Record the first successful action. Reconnect USB and check uptime, crash record and Home. If needed, use the [ten-second forced restart](https://www.fiio.com/newsinfo/1132454.html) without touching the rocker. A fresh boot supports functional restart. Voltage and current measurements are still needed to establish rail collapse and off-state drain.

## Replay

```sh
cargo test --offline --locked -p opendac-board --test cutoff
./scripts/player.sh build
cargo test --offline --locked --release -p opendac-sim --test standby --test display_timeout -- --ignored
cargo test --offline --locked --release -p opendac-sim --test nano_endurance usb_shutdown -- --ignored
cargo test --offline --locked -p opendac-board --features player --test usb_file
```

The [linked tests](../../sim/tests/standby.rs) use GPIO input during playback, in Settings and at both USB waiting screens. They check cancellation, idle peripherals and shutdown lockout. The [idle replay](../../sim/tests/display_timeout.rs) checks input reset, quiescence and delayed latch release. The [fault tests](../../sim/tests/nano_endurance.rs) also exercise a failed OLED transfer and shutdown near end of track. These simulations do not measure physical power, analog audio or a host streaming over USB.

## Low battery

The [factory gauge](../../src/battery.rs) requires 21 consecutive fresh channel 0 readings below 3450 on the factory scale. At the nominal 250 ms cadence this takes about five seconds. Raw 706 qualifies and 707 clears the run. Two seconds without a valid sample or a USB supply transition clears the history. Only the low flag triggers shutdown. Percentages do not control it. This threshold has no independent voltage calibration.

The linked replay passed with recovery, missed conversions, sustained USB, detach and a final low run during WAV playback. It checks that playback is still active after 4.7 seconds, then verifies quiescence, audio and storage retirement and click lockout. The [USB File packet tests](../../board/tests/usb_file.rs) passed with exit blocked at each of 16 packets per two-sector write on each disk, through the final eject acknowledgement. The firmware checks sharing before acting on the gauge or a hold and stops polling new commands once exit is selected. Recovery or attachment while sharing withdraws a pending low indication.

## Hardware baseline

On December 24, 2026 the connected OpenDAC Live unit answered 12 [read-only battery requests](058-telemetry.md) on its existing firmware. BAT1 advanced from 34935 to 34949 samples with zero supply edges, B-valid and GPIO2.3 high, raw 1004–1005 and scale 4902–4907. This baseline does not verify the new candidate. On HW 1.0.0 repeat the [hardware comparison](058-battery.md#hardware-checks) while browsing and playing with an unloaded jack. Record the physical OLED before and after disconnect and compare the retained detached sample, edge count and live readings on reconnect. No analog or rail-off measurement is implied.

## HW 1.0.0 installation on December 24, 2026

Before the GPIO change, the owner initiated shutdown on `cc506c9811`. USB still answered with PWR1 stage 4, blocked byte zero and a blank mirror. After the forced restart instructions, the host observed Running, uptime 1.579 seconds, Home and a clear crash record.

The experimental `d7757077e2` build passed the host suite, all 18 distribution checks and 23 artifact digest comparisons. Loader C262 reported 983,040 sectors. Both full preimages matched the saved primary and stock secondary. Full readback after installation matched the new primary candidate and unchanged stock secondary. After reset, USB Control reported DAC ID 43 13 10, flags 3, route 2, Running and no crash. USB B-valid and GPIO2.3 were high. ADC0 read 1005–1006, with sample count advancing from 14 to 455 and zero supply transitions during the initial observation. The [linked latch replay](059-latch-sim.md) exercises the cutoff path separately. USB boot alone leaves battery shutdown, restart and electrical behavior unverified.

## Battery restart on HW 1.0.0

On December 24, 2026 the owner tested the wheel shutdown on battery with `d7757077e2` installed and reported that a three-second press brought the Nano back. No ten-second forced restart was needed. The Mac observed USB disappearance and later OpenDAC Live enumeration. Reported uptime fell from 113.463 seconds before disconnect to 53.909 seconds on return. BAT1 samples restarted (455 before, 247 on a later read after reconnect), with one USB transition and a retained battery sample of 879 (4291 factory scale) followed by 886 (4326) on USB. PWR1 was Running and unblocked, Home was visible in the mirror, DAC ID and flags were unchanged and the crash record was empty.

This is one functional battery restart. Use a three-second hold for power-on. The minimum press duration was not measured. The latch voltage, rail collapse, battery current and shutdown with USB attached still need separate checks.
