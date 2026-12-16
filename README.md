# EchoLab

Rust audio tools and firmware experiments for the FiiO Snowsky Echo Nano.

The desktop simulator and offline Cortex-M3 build share one Rust library. The embedded build runs in an emulator only. **No file in this repository is ready to flash.**

![EchoLab simulator showing the 440 Hz sine tool](docs/simulator.png)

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
| [sim](sim) | Desktop controls, screen rendering and WAV export |
| [board](board/README.md) | RK NanoD register definitions, linker assumptions and offline startup verification |
| [Research](docs/standalone.md) | Nano firmware comparison, hardware evidence and recovery questions |

Choose Waveform, Noise, Sweep or Stereo Check with the wheel. The orange button saves the selected signal as a WAV. See [audio measurements and limits](docs/audio.md) for levels, duration and channel routing.

The original sine oscillator renders signed 16-bit mono samples at 48 kHz, with a peak of −20 dBFS and a frequency range of 20 Hz to 20 kHz. The build generates the quarter-wave lookup table on the host. Rendering uses integer math and no heap.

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
