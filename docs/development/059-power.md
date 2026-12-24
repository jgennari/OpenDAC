# Nano sleep and shutdown

With the screen awake, press and hold the wheel. Back still acts after 550 ms. Release before 1.5 seconds for normal controls. Turn the wheel to cancel a longer hold.

| Time since press | OLED | Action |
|---|---|---|
| 1.5 to under 2.5 seconds | SLEEP | Release to stop playback and sleep. A fresh click wakes the display and leaves playback stopped. |
| 2.5 to under 4 seconds | SHUT DOWN | Release to cancel. Earlier navigation stays in effect. |
| 4 seconds | Shutdown requested | Wait for retirement. Reset is required to restart. |

Eject every shared volume on the host first. A hold begun during sharing is ignored for power actions. Back can leave the File or DAC waiting screen before the power action. The [Control shutdown sequence](../firmware/power.md#player-shutdown-over-usb-control) checks audio stop, storage retirement and OLED standby in order. Only PWR1 Quiesced with the blocked byte clear confirms completion. A blank screen alone proves neither successful retirement nor loss of power. GPIO2.6 stays unchanged.

## Replay

```sh
./scripts/player.sh build
cargo test --offline --locked --release -p opendac-sim --test standby -- --ignored
cargo test --offline --locked --release -p opendac-sim --test nano_endurance usb_shutdown -- --ignored
cargo test --offline --locked -p opendac-board --features player --test usb_file
```

The [linked tests](../../sim/tests/standby.rs) use GPIO input during playback, in Settings and at both USB waiting screens. They check cancellation, idle peripherals, a consumed wake click, retained volume and shutdown lockout. The [fault tests](../../sim/tests/nano_endurance.rs) also exercise a failed OLED transfer and shutdown near end of track. These simulations do not measure physical power, analog audio or a host streaming over USB.

## Low battery

The [factory gauge](../../src/battery.rs) requires 21 consecutive fresh channel 0 readings below 3450 on the factory scale. At the nominal 250 ms cadence this takes about five seconds. Raw 706 qualifies and 707 clears the run. Two seconds without a valid sample or a USB supply transition clears the history. Only the low flag triggers shutdown. Percentages do not control it. This threshold has no independent voltage calibration.

The linked replay passed with recovery, missed conversions, sustained USB, detach and a final low run during WAV playback. It checks that playback is still active after 4.7 seconds, then verifies quiescence, audio and storage retirement and click lockout. The [USB File packet tests](../../board/tests/usb_file.rs) passed with exit blocked at each of 16 packets per two-sector write on each disk, through the final eject acknowledgement. The firmware checks sharing before acting on the gauge or a hold and stops polling new commands once exit is selected. Recovery or attachment while sharing withdraws a pending low indication.

## Hardware baseline

On December 24, 2026 the connected OpenDAC Live unit answered 12 [read-only battery requests](058-telemetry.md) on its existing firmware. BAT1 advanced from 34935 to 34949 samples with zero supply edges, B-valid and GPIO2.3 high, raw 1004–1005 and scale 4902–4907. This baseline does not verify the new candidate. On HW 1.0.0 repeat the [hardware comparison](058-battery.md#hardware-checks) while browsing and playing with an unloaded jack. Record the physical OLED before and after disconnect and compare the retained detached sample, edge count and live readings on reconnect. No analog or rail-off measurement is implied.
