# Digital battery observations

Run only the read-only test with one Nano in USB Control and other HID clients closed.

```sh
cargo test --locked --offline -p opendac-sim --test device_usb battery_observations -- --ignored --nocapture
```

The BAT1 feature request uses opcode 0x1d with zero payload. Reply byte 8 contains B-valid, GPIO2.3 and observation-valid in bits 0 through 2. Little-endian u32 counters at bytes 12 and 16 track completed samples and observed B-valid transitions. Bytes 20 and 32 start the latest and last detached sample records. Each contains validity and GPIO bytes, raw and factory-scaled u16 values, two reserved bytes and u32 age in milliseconds. History lasts until reboot. Reconnect without restarting to inspect the last detached reading. Compare ages and edge counts with the physical OLED during the [hardware checks](058-battery.md#hardware-checks). These readings cannot establish battery current, calibrated voltage or remaining capacity.
