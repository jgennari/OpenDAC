# EchoLab desktop simulator

Run from the repository root on macOS with `cargo run --locked -p echolab-sim`. See the [project guide](../README.md) for the Finder app.

The simulator opens on **Sine Tone** at 440 Hz. Click the wheel to enter, press Next for 1 kHz, then press Play to save a two-second WAV. Nothing plays automatically.

| Action | Mouse or trackpad | Keyboard |
|---|---|---|
| Turn | Scroll, drag around the rim, or drag the center vertically | Up / Left for previous, Down / Right for next |
| Select | Click the wheel | Return |
| Back | Hold the wheel for 550 ms | Hold Return, press Esc or press Backspace |
| Previous / next preset or fixed signal | Left / right transport button | `[` / `]` |
| Save WAV | Orange Play button | Space |

## Tools

- **Sine Tone** starts with 1 Hz steps. Click to switch between 1 Hz and 100 Hz. The range is 20 Hz to 20 kHz.
- **Note to Hz** previews equal-tempered pitches from A0 to C8, rounded to whole Hz. Click to apply a note. The header shows the active frequency that Play will export.
- **Waveform** lets you turn through square, triangle, saw and sine. Click to tune with the same frequency and step controls as Sine Tone. Back returns to shape selection.
- **Noise** offers white, pink and brown.
- **Sweep** runs from 20 Hz to 20 kHz in ten seconds. Choose linear or logarithmic.
- **Stereo Check** offers left only, right only, both in phase and right inverted. All use a 1 kHz sine.
- **Screen Timeout** defaults to Always On. Turn to choose 15, 30 or 60 seconds. Click to return. The first input after blanking only wakes the display.

On Noise, Sweep and Stereo Check, turn or use Previous / Next to choose a signal. Click to return home. On all other tools Previous / Next changes the shared frequency preset. Back keeps the selected tool highlighted. Settings last for the current session.

## WAV files

Play works from any awake screen. On Home, Play saves the highlighted tool’s current selection. Notes and Timeout export the active sine tone. Files contain 48 kHz signed 16-bit PCM with short fades. Stereo Check writes two channels. All other tools write mono. Sweeps last ten seconds and other signals last two. See [signal levels and limits](../docs/audio.md). The OLED reports success or failure. The terminal prints the path or the error.

- The macOS app creates `~/Music/EchoLab` on the first export when its executable is in `.app/Contents/MacOS`.
- Cargo and standalone CLI runs save in the current working directory.

Takes are numbered, for example `echolab-440Hz-01.wav`. Existing takes are preserved.

## Headless verification

The window and headless modes use the same allocation-free [UI](../src/ui/mod.rs) and packed 512-byte framebuffer. Use `--snapshot` for the full panel at 2× scale or `--oled` for an exact 128 × 32 black-and-white PNG. Neither opens a window.

```sh
cargo test --locked -p echolab -p echolab-sim
cargo run --locked -p echolab-sim -- --snapshot /tmp/echolab-home.png
cargo run --locked -p echolab-sim -- --oled /tmp/tone.png select next
cargo run --locked -p echolab-sim -- --oled /tmp/blank.png -1 select 1 wait=15000
cargo run --locked -p echolab-sim -- --oled /tmp/awake.png -1 select 1 wait=15000 select
```

Each command starts fresh. Actions run left to right. Signed integers turn the wheel by that many detents. Other actions are `select`, `back`, `prev`, `next`, `wait=MS` and `play`. Only `play` writes a WAV. The last two examples show blanking and wake-only input.

To export pink noise, a log sweep or a stereo polarity check, run these commands from the repository root.

```sh
cargo run --locked -p echolab-sim -- --oled /tmp/pink.png 3 select 1 play
cargo run --locked -p echolab-sim -- --oled /tmp/log.png 4 select 1 play
cargo run --locked -p echolab-sim -- --oled /tmp/polarity.png 5 select 3 play
```

The panel is a desktop design. The simulator does not access hardware or verify device wiring, display timing or audio output.
