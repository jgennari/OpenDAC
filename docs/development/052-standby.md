# Wheel standby

In local player and USB Control mode, hold the wheel down for five seconds to enter standby. The player stops audio, retires storage, and blanks the OLED through the existing shutdown sequence. The shorter Back gesture can still occur during the hold. Firmware times five seconds of continuous sampled assertion from the startup-filtered GPIO2.5 level. This is the active-high top Power switch used for wheel clicks. The 24-bit SysTick uses the 48 MHz core clock recorded at the USB loader handoff. [Board map](../hardware/board-map.md#power-click-and-side-controls) · [Clock snapshot](../hardware/audio-hardware.md#usb-handoff-on-hw-100)

Release the wheel, then click it to wake the display. Firmware waits for a stable release after entry and debounces both edges of the new click. The wake click is consumed. Playback stays stopped, and the player can mount the card again when needed. USB Control stays available for status and frame reads. An explicit USB Shutdown command keeps the player quiesced until reset, including when sent during wheel standby.

The File and DAC personalities retain their existing behavior. Standby uses the existing playback and storage teardown and leaves board power control alone. The linked test also covers standby without a Control host enumeration. Standby timing and power draw on a physical Nano still need measurement.

## Linked firmware verification

Run from the repository root.

```sh
./scripts/player.sh build
cargo test --offline --locked --release -p opendac-sim --test standby -- --ignored
```

The Virtual Nano test holds the simulated wheel through GPIO input while a WAV plays in the background. It checks the five-second threshold, OLED blanking, TX and DMA retirement, IRQ closure, storage and decoder idle, and codec mute and rail retirement. It then checks that the original hold and release keep the panel off, that a fresh click wakes it, and that playback stays stopped. A second test checks that USB Shutdown during standby disables wheel wake.
