# EchoLab desktop simulator

Run from the repository root on macOS with `cargo run --locked -p echolab-sim`. See the [project guide](../README.md) for the Finder app.

The simulator opens silently in **Music → Library**, with **Folders** selected. At the library root, hold the wheel or press **Esc** to go Home with **Music** highlighted. Click **Music** from Home to return to the browser.

For a tone, turn three steps forward from **Music** on Home and click **Sine Tone**. Set the Mac output volume low. Press Next for 1 kHz, then press Space to start the continuous tone. Turn the wheel to retune it and press Space again to stop. To start with **Sine Tone** highlighted on Home, run `cargo run --locked -p echolab-sim -- --diagnostics`.

The player starts with the wheel on the left and buttons above. Press **R** to switch to the wheel on the right and buttons below. From left to right, the buttons are Play/Pause, Previous and Next with the wheel on the left, or Previous, Next and Play/Pause with the wheel on the right. The OLED and desktop shortcuts stay upright. Rotation preserves playback, selection and sleep state. Drag down to advance and up to go back through a list in either orientation.

| Action | Mouse or trackpad | Keyboard |
|---|---|---|
| Turn | Scroll over the wheel or drag it vertically | Up / Left for previous, Down / Right for next |
| Select | Click the wheel | Return |
| Back | Hold the wheel for 550 ms | Hold Return, press Esc or press Backspace |
| Previous / next | Left / right end of the rocker | `[` / `]` |
| Play / Pause or Stop on macOS | Short button near the wheel | Space |

## Bench Test

From the library root, go Back to Home. Turn one step forward from **Music** to **Bench Test**, click the wheel, then press **Space** or Play. Follow the current signal and progress on the OLED. The test stops automatically after 30 seconds. Press Play again to stop early.

| Elapsed time | Signal |
|---|---|
| 0–4 s | Left, right, both in phase, then right inverted |
| 4–7 s | 1 kHz sine, then square, triangle and saw at 440 Hz |
| 7–10 s | White, pink and brown noise, then A4 at 440 Hz |
| 10–20 s | Linear sweep from 20 Hz to 20 kHz |
| 20–30 s | Logarithmic sweep over the same range |

This test plays through the Mac. The [Signal Bench CLI](../docs/bench.md) supports offline matrices and supervised scope runs on compatible firmware.

## Live Device on macOS

Connect a Nano running EchoLab Live firmware to the Mac with a USB data cable. The upper-left target menu starts on **Simulator**. When exactly one compatible Nano is detected, select **EchoLab Nano** to connect. Plugging in a device leaves the simulator active. You can also launch directly into Live Device.

```sh
cargo run --locked -p echolab-sim -- --live
```

The window title shows connection details. Once connected, the OLED in the window mirrors the Nano's screen, including when no physical OLED is attached. Use the wheel, rocker and play button on the panel, or the corresponding keyboard controls above. **R** changes the orientation of the desktop panel. Choose **Simulator** to return to the simulator.

In Live Device, inputs go to the Nano. Local playback and folder drops are available in simulator mode. The regular Live menu stays silent. The experimental bench build supports explicitly armed scope output.

### Reboot into Rockchip USB Loader

With Live Device connected, click **Boot to Loader** and then **Confirm Loader**. Choose **Cancel** to keep using the Nano. This sends a reboot request over the current USB connection and leaves both firmware slots unchanged.

The window title reports whether the Nano acknowledged the request. The mirror disconnects while Loader is active and reconnects when EchoLab Live starts again. Before using a flashing tool, [verify Loader separately](../docs/usb-loader-return.md) even if the request timed out.

### Standalone USB commands

Close the EchoLab Live window before running a standalone USB command.

```sh
cargo run --locked -p echolab-sim -- --live-log
```

The log shows device status, OLED health, the input counter, uptime, frame revision and the DAC ID when available. DAC identification is unavailable in the silent menu firmware.

Deployment can run a one-shot health check on macOS.

```sh
target/debug/echolab-sim --live-health
```

The check requires one EchoLab Live device, increasing diagnostic uptime and a complete framebuffer from a single revision. It prints one JSON line with `dac_id` (three byte values or `null`), `checksum` (unsigned FNV-1a over the 512 framebuffer bytes in wire order), `flags` and `uptime_ms`. A failed check exits nonzero and reports the error on stderr.

Use the loader command to explicitly request that the Nano reboot into its loader.

```sh
cargo run --locked -p echolab-sim -- --live-loader
```

## Music

Drop a folder from Finder onto the simulator or pass it on launch.

```sh
cargo run --locked -p echolab-sim -- --music "$HOME/Music"
```

Choose **Folders**, **Artists**, **Albums** or **All Tracks**. Turn to move the highlight and click to open a group or play a track. In Now Playing, turn to change volume, click to browse while the track plays, or hold to stop and return to the track. Space pauses or resumes in Now Playing and brings the active session back from the browser. See [Music](../docs/music.md) for format support and limits.

## Tools

- **Sine Tone** starts with 1 Hz steps. Click to switch between 1 Hz and 100 Hz. The range is 20 Hz to 20 kHz.
- **Note to Hz** previews equal-tempered pitches from A0 to C8, rounded to whole Hz. Click to apply a note. The header shows the active frequency used for playback.
- **Waveform** lets you turn through square, triangle, saw and sine. Click to tune with the same frequency and step controls as Sine Tone. Back returns to shape selection.
- **Noise** offers white, pink and brown.
- **Sweep** runs from 20 Hz to 20 kHz in ten seconds. Choose linear or logarithmic.
- **Stereo Check** offers left only, right only, both in phase and right inverted. All use a 1 kHz sine.
- **[Bench Test](#bench-test)** runs the 30-second sequence and keeps the display awake during playback.
- **Screen Timeout** defaults to Always On. Turn to choose 15, 30 or 60 seconds. Click to return. The first input after blanking only wakes the display.

On the home list, left moves up and right moves down. On Noise, Sweep and Stereo Check, turn or use Previous / Next to choose a signal. Click to return home. On all other tools Previous / Next changes the shared frequency preset. Back keeps the selected tool highlighted. Settings last for the current session.

## Playback on macOS

The following controls apply to test signals. Home uses the highlighted tool’s current selection. Notes and Timeout use the active sine tone. On Notes, click to apply a pitch before previewing it.

The status indicator sits below the device. Changing a value never starts audio. Navigating to another screen, changing signal type, screen timeout, focus loss and closing the window all stop playback.

- **Tones and waveforms** continue until stopped. Enter Sine Tone or the tuning page of Waveform before pressing Play. Turn to change frequency live, click to change step size or use Previous / Next for presets.
- **Noise and Stereo Check** run once for two seconds. **Sweep** runs once for ten seconds. Press Play again to repeat.

Playback streams at one quarter of the source amplitude and creates no file. See [signal levels and limits](../docs/audio.md). On other desktop systems you can render and export signals without audio playback.

## Headless verification

The window and headless modes use the same allocation-free [UI](../src/ui/mod.rs) and packed 512-byte framebuffer. Use `--snapshot` for the full panel at 2× scale or `--oled` for an exact 128 × 32 black-and-white PNG. Neither opens a window or audio output.

```sh
cargo test --locked -p echolab -p echolab-sim
cargo run --locked -p echolab-sim -- --snapshot /tmp/echolab-library.png
cargo run --locked -p echolab-sim -- --snapshot /tmp/echolab-wheel-right.png rotate
cargo run --locked -p echolab-sim -- --oled /tmp/tone.png back 3 select next
cargo run --locked -p echolab-sim -- --oled /tmp/bench.png back 1 select
cargo run --locked -p echolab-sim -- --diagnostics --oled /tmp/blank.png -1 select 1 wait=15000
cargo run --locked -p echolab-sim -- --diagnostics --oled /tmp/awake.png -1 select 1 wait=15000 select
```

Each command starts fresh. Actions run left to right. Each `rotate` toggles the case orientation for `--snapshot` and leaves `--oled` unchanged. Signed integers turn the wheel by that many detents. Use `select`, `back`, `prev` and `next` to navigate. Use `wait=MS` to advance the UI timer and `hello` to render the Hello framebuffer. The last two examples use the diagnostic startup to show blanking and wake-only input.

For a folder containing tracks and no subfolders, set `album` to its path and preview a paused track. Music `play` simulates transport without decoding or playing audio.

```sh
cargo run --locked -p echolab-sim -- --music "$album" --oled /tmp/paused.png select play play
```

Use `export` to write a signal WAV. For test signals, headless `play` remains a silent alias for `export`.

To export pink noise, a log sweep or a stereo polarity check, run these commands from the repository root.

```sh
cargo run --locked -p echolab-sim -- --diagnostics --oled /tmp/pink.png 3 select 1 export
cargo run --locked -p echolab-sim -- --diagnostics --oled /tmp/log.png 4 select 1 export
cargo run --locked -p echolab-sim -- --diagnostics --oled /tmp/polarity.png 5 select 3 export
```

The [physical design](../docs/device.md) uses an 84 × 23 mm chassis at 12 logical pixels per millimeter. Resize the window to scale the scene. The screen uses the shared framebuffer and nearest-neighbor sampling.
