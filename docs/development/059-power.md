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
cargo test --offline --locked -p opendac-board --test usb_file
```

The [linked tests](../../sim/tests/standby.rs) use GPIO input during playback, in Settings and at both USB waiting screens. They check cancellation, idle peripherals, a consumed wake click, retained volume and shutdown lockout. The [fault tests](../../sim/tests/nano_endurance.rs) also exercise a failed OLED transfer and shutdown near end of track. These simulations do not measure physical power, analog audio or a host streaming over USB.
