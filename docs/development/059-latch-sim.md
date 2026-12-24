# Virtual Nano power hold

Virtual Nano starts with GPIO2.6 selected as GPIO and set to output high in
GPIO2 DR and DDR. The watchdog starts disabled with its clock ungated, matching the observed USB handoff clock register. Its MMIO model
stores register values without simulating watchdog expiry.

The [linked standby tests](../../sim/tests/standby.rs) observe GPIO2.6 through
`Nano::power_hold_output()`. They check that Sleep and explicit Control HID
Shutdown keep the latch high. Wheel shutdown waits for quiescence and wheel
release. Sustained low battery leaves the latch high during the one-second
quiesced delay. USB B-valid defers the drop until a continuous one-second detach
interval. The simulator keeps running after the latch goes low, so these tests
cover register behavior only. Physical rail behavior remains unverified.

Run the replay with an updated player ELF.

```sh
NANO_RX=/absolute/path/to/player cargo test --offline --locked --release \
    -p opendac-sim --test standby -- --ignored
```
