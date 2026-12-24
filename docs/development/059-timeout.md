# Display timeout during playback

On the Nano, select **Settings → Screen Timeout → 15 seconds**. With a track playing, leave Now Playing idle until the OLED blanks. Click the wheel to restore Now Playing. The wake gesture is consumed, so the click release leaves playback running. Return to Files to see the previously highlighted row.

## Linked Virtual Nano check

Run from the repository root.

```sh
./scripts/player.sh build
cargo test --offline --locked --release -p opendac-sim --test display_timeout -- --ignored
```

The [linked regression](../../sim/tests/display_timeout.rs) plays the first of two WAVs from a virtual SD card and moves the Files cursor to the second track. It reopens Now Playing and checks that the emulated OLED is visible at 14.75 seconds and blank at 15.25 seconds after the last input. A GPIO wheel click restores the playing track, and Back restores the second row's highlight.

The test verifies 48 kHz stereo PCM cadence before, during and after blanking and wake. The captured samples must retain the fixture's opposite-polarity channel pattern throughout. Guest playback telemetry also checks source progress, active track length, and zero reported faults and DMA underruns. These observations cover the linked firmware and simulated OLED and I²S peripherals. Physical OLED timing, display current and analog output require hardware measurements.
