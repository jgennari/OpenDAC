# EchoLab

Rust audio tools and firmware experiments for the FiiO Snowsky Echo Nano.

Our target is the Echo Nano with hardware 1.0.0 and software 1.6.0, confirmed on the player’s About screen.

The desktop simulator and offline Cortex-M3 build share one Rust library. The embedded build runs in an emulator only. **No file in this repository is ready to flash.**

![EchoLab simulator showing the logarithmic sweep tool](docs/simulator.png)

## Try the simulator on macOS

Build a local app, then launch it from Finder or the terminal. The app saves WAVs in `~/Music/EchoLab`.

```sh
./scripts/mac-app.sh
open target/release/EchoLab.app
```

For development, run directly from Cargo to save WAVs in the current directory.

```sh
cargo run --locked -p echolab-sim
```

Turn the wheel to navigate, press to select and hold to go back. See the [simulator guide](sim/README.md) for keyboard controls and WAV export.

## How the pieces fit

| Location | Responsibility |
|---|---|
| [src](src) | Shared `no_std` navigation, 128 × 32 monochrome display and signal generators |
| [sim](sim) | Desktop controls, screen rendering, audio playback and WAV export |
| [board](board/README.md) | RK NanoD register definitions, linker assumptions and offline startup verification |
| [Research](docs/standalone.md) | Nano firmware comparison, hardware evidence and recovery questions |

Choose Waveform, Noise, Sweep or Stereo Check with the wheel. Start with low volume. The orange button or Space starts and stops playback. Press W to save a WAV without playing it. See [audio measurements and limits](docs/audio.md) for levels, duration and channel routing.

The original sine oscillator renders signed 16-bit mono samples at 48 kHz, with a peak of −20 dBFS and a frequency range of 20 Hz to 20 kHz. The build generates the quarter-wave lookup table on the host. Rendering uses integer math and no heap.

## What runs offline

The [wheel and button decoder](docs/controls.md) converts simulated pin samples into menu events. The [OLED driver](docs/oled.md) sends those screens to a test transport for both page mappings found in 1.6.0. Run `cargo test -p echolab-board --test navigation` to check that scrolling, selecting and holding Back restores the same pixels.

GPIO2.15 appears in both the rotation sampler and a possible display reset sequence. Keep physical pin control disabled until the overlap is understood. The power button wiring and display profile also remain open. Battery savings have not been measured.

## Recovery status

Experimental installation remains on hold. See the [recovery evidence and read-only stock image checker](docs/recovery.md) for the known 1.6.0 and 3.0.0 files and the unresolved loader questions.

## Development

```sh
rustup target add thumbv7m-none-eabi
./scripts/check.sh
```

See [board verification](board/README.md) to compare a native run with a Cortex-M3 emulator using Python and Unicorn.

Generate a five-second 1 kHz reference WAV on a computer with FFmpeg installed.

```sh
cargo run --example tone | ffmpeg -f s16le -ar 48000 -ac 1 -i - tone.wav
```

Start with low playback volume. Digital amplitude alone does not determine listening level.
