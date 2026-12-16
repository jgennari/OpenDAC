# EchoLab desktop simulator

Run from the repository root on macOS with `cargo run --locked -p echolab-sim`. See the [project guide](../README.md) for the Finder app.

The simulator opens on **Sine Tone** at 440 Hz. It starts silent. Set the Mac output volume low before playing. Click the wheel to enter, press Next for 1 kHz, then press Space to start a continuous tone. Turn the wheel to retune it. Press Space again to stop. Press W to save the selected signal.

The player starts with the wheel on the left and buttons above. Press **R** to switch to the wheel on the right and buttons below. From left to right, the buttons are Play/Pause, Previous and Next with the wheel on the left, or Previous, Next and Play/Pause with the wheel on the right. The OLED and desktop shortcuts stay upright. Rotation preserves playback, selection and sleep state. Drag down to advance and up to go back through a list in either orientation.

| Action | Mouse or trackpad | Keyboard |
|---|---|---|
| Turn | Scroll over the wheel or drag it vertically | Up / Left for previous, Down / Right for next |
| Select | Click the wheel | Return |
| Back | Hold the wheel for 550 ms | Hold Return, press Esc or press Backspace |
| Previous / next | Left / right end of the rocker | `[` / `]` |
| Play / Pause or Stop on macOS | Short button near the wheel | Space |
| Save WAV | Save WAV below the player | W |

## Music

Drop a folder from Finder onto the simulator or pass it on launch.

```sh
cargo run --locked -p echolab-sim -- --music "$HOME/Music"
```

Turn to browse, click to open a folder or inspect a track, then use Space to play or pause. Hold the wheel to go back. See [Music](../docs/music.md) for format support and limits. Save WAV applies only to test signals.

## Tools

- **Sine Tone** starts with 1 Hz steps. Click to switch between 1 Hz and 100 Hz. The range is 20 Hz to 20 kHz.
- **Note to Hz** previews equal-tempered pitches from A0 to C8, rounded to whole Hz. Click to apply a note. The header shows the active frequency used for playback and export.
- **Waveform** lets you turn through square, triangle, saw and sine. Click to tune with the same frequency and step controls as Sine Tone. Back returns to shape selection.
- **Noise** offers white, pink and brown.
- **Sweep** runs from 20 Hz to 20 kHz in ten seconds. Choose linear or logarithmic.
- **Stereo Check** offers left only, right only, both in phase and right inverted. All use a 1 kHz sine.
- **Screen Timeout** defaults to Always On. Turn to choose 15, 30 or 60 seconds. Click to return. The first input after blanking only wakes the display.

On the home list, left moves up and right moves down. On Noise, Sweep and Stereo Check, turn or use Previous / Next to choose a signal. Click to return home. On all other tools Previous / Next changes the shared frequency preset. Back keeps the selected tool highlighted. Settings last for the current session.

## Playback on macOS

The following controls apply to test signals. Home uses the highlighted tool’s current selection. Notes and Timeout use the active sine tone. On Notes, click to apply a pitch before previewing it.

The status indicator sits below the device. Changing a value never starts audio. Navigating to another screen, changing signal type, screen timeout, focus loss and closing the window all stop playback.

- **Tones and waveforms** continue until stopped. Enter Sine Tone or the tuning page of Waveform before pressing Play. Turn to change frequency live, click to change step size or use Previous / Next for presets.
- **Noise and Stereo Check** run once for two seconds. **Sweep** runs once for ten seconds. Press Play again to repeat.

Playback streams at one quarter of the export amplitude. It creates no file. Export always saves a complete take at the original level, even during playback. Export captures the current settings for two seconds, or ten seconds for a sweep. See [signal levels and limits](../docs/audio.md). On other desktop systems playback is unavailable and export still works.

## WAV files

Click **Save WAV** or press **W**. Files contain 48 kHz signed 16-bit PCM with short fades. Stereo Check writes two channels. All other tools write mono. The OLED reports success or failure. The terminal prints the path or the error.

- The macOS app creates `~/Music/EchoLab` on the first export when its executable is in `.app/Contents/MacOS`.
- Cargo and standalone CLI runs save in the current working directory.

Takes are numbered, for example `echolab-440Hz-01.wav`. Existing takes are preserved.

## Headless verification

The window and headless modes use the same allocation-free [UI](../src/ui/mod.rs) and packed 512-byte framebuffer. Use `--snapshot` for the full panel at 2× scale or `--oled` for an exact 128 × 32 black-and-white PNG. Neither opens a window or audio output.

```sh
cargo test --locked -p echolab -p echolab-sim
cargo run --locked -p echolab-sim -- --snapshot /tmp/echolab-home.png
cargo run --locked -p echolab-sim -- --snapshot /tmp/echolab-wheel-right.png rotate
cargo run --locked -p echolab-sim -- --oled /tmp/tone.png select next
cargo run --locked -p echolab-sim -- --oled /tmp/blank.png -1 select 1 wait=15000
cargo run --locked -p echolab-sim -- --oled /tmp/awake.png -1 select 1 wait=15000 select
```

Each command starts fresh. Actions run left to right. Each `rotate` toggles the case orientation for `--snapshot` and leaves `--oled` unchanged. Signed integers turn the wheel by that many detents. Other actions are `select`, `back`, `prev`, `next`, `wait=MS` and `export`. Use `export` to write a WAV. For test signals, the old headless `play` command remains a silent alias for `export` for existing scripts. The last two examples show blanking and wake-only input.

To export pink noise, a log sweep or a stereo polarity check, run these commands from the repository root.

```sh
cargo run --locked -p echolab-sim -- --oled /tmp/pink.png 3 select 1 export
cargo run --locked -p echolab-sim -- --oled /tmp/log.png 4 select 1 export
cargo run --locked -p echolab-sim -- --oled /tmp/polarity.png 5 select 3 export
```

The [physical design](../docs/device.md) uses an 84 × 23 mm chassis at 12 logical pixels per millimeter. Resize the window to scale the scene. The screen uses the shared framebuffer and nearest-neighbor sampling. The simulator does not connect to the Nano or verify its wiring, display timing or audio output.
