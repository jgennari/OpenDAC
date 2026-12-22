# USB Control shutdown verification

Use the [Control report format](../firmware/power.md#player-shutdown-over-usb-control) to request quiescence and poll its result. A command reply at SilenceAudio acknowledges acceptance. Only Quiesced with the blocked byte clear confirms completion. Reset is required before local input or host control can start work again.

From the workspace root, build the Virtual Nano ELF and run the linked firmware through the simulated USB feature-report path.

```sh
./scripts/player.sh virtual build
cargo test --offline --locked --release -p opendac-sim --test nano_endurance usb_shutdown -- --ignored --nocapture
cargo test --offline --locked -p opendac-board --test power_cycle
```

The active WAV case begins with audible stereo, rejects a malformed request and stops the track early. It submits the shutdown report while a paced OLED transfer is in flight and checks the emulated I²S, DMA/IRQ, SD, worker/clock and codec/rail states. It then checks that local input, Control input, loader requests, a card change and USB re-enumeration leave the panel blank and do not restart TX. A late-WAV case verifies that the queued MP3 does not start. The injected OLED NACK case checks sticky failure at BlankDisplay after SD retirement. Restoring ACK does not clear the latch.

## Session and power branch results before CAL integration

All 15 linked Virtual Nano endurance cases passed, including the three shutdown cases and 100 repeated timed stops. The Control EP0 enumeration and Music → USB File → USB DAC → Music handoff checks each passed. The board power-cycle test, four panel-bus tests and 22 SD tests passed. Offline memory qualification reported 1,148 bytes between low RX and the high page in the 152 KiB build and 34,940 bytes in the 192 KiB build.

The model exposes digital state and PCM samples. The tests do not measure analog mute depth, power transients, rail current, battery life, physical reset or watchdog margins. The build uses the 152 KiB Virtual Nano profile. The separately linked 192 KiB hardware profile is private. Build and memory qualification are offline and do not authorize physical installation.
