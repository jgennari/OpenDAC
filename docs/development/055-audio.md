# USB DAC digital replay

USB DAC starts at the effective player volume and updates the same software gain from the wheel while the host streams stereo 48 kHz PCM16. Gain changes ramp over 480 frames from the current gain. The board collects independent unsigned PCM peaks before gain, including the full magnitude of `i16::MIN`, and publishes them every 125 ms. It clears the peak window and requests the connected or waiting display when the route stops. The player services I²S and USB while drawing the frame and between OLED transfer bytes. The packet timeout begins after guarded codec startup, so startup latency cannot cancel the stream.

The linked Nano test configures the actual USB DAC personality over EP0 and sends 48 stereo frames per millisecond through the simulated endpoint 2 RX FIFO. It compares both I²S slots at constant gain, checks the live ramp and uninterrupted wire output during redraw, and compares the OLED against the UI's expected peaks and overlay. It then stops and restarts with swapped inputs, resets the bus during playback, and re-enumerates USB Control.

```sh
cargo test --offline --locked -p opendac-board \
  --features audio-engine-output-irq --test usb_personalities
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release \
  -p opendac-sim --test nano linked_usb_dac_pcm_and_panel -- --ignored --exact
```

The model advances one USB frame per injected packet and does not simulate PHY timing, host scheduling jitter, suspend, or cable removal. Guarded codec startup drops initial packets while the output powers up. Physical host interoperability, display timing, and measured analog gain remain unverified. See the [USB modes guide](../firmware/usb-modes.md).

USB Control, File and DAC share one compiled polling loop with callbacks for reports and OUT packets. DAC reads the endpoint enable bit before the USB frame number and uses that snapshot through the whole poll. This avoids selecting stale frame parity when a transfer completes between register reads. Each steady 160 ms replay window checks acceptance of all 160 USB packets as well as the complete stereo output.
