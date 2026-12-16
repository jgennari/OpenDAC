# EchoLab

Rust audio tools and firmware experiments for the FiiO Snowsky Echo Nano.

Our target is the Echo Nano with hardware 1.0.0 and software 1.6.0, confirmed on the player’s About screen.

The desktop simulator and the standalone Cortex-M3 startup share one Rust library. The Nano ran the standalone Hello screen and returned to stock USB storage after restoration. The [interactive menu](docs/menu.md) ran on hardware with one row per detent, wheel click to select, pitch adjustment and hold to return. Hardware music playback and test signals are still in development.

![EchoLab simulator showing the logarithmic sweep tool](docs/simulator.png)

The simulator starts with the wheel on the left and the buttons above the display, matching the owner’s boot orientation. Press **R** to rotate the case while keeping the OLED upright.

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

Drag a folder of WAV, FLAC or MP3 files onto the window to open [Music](docs/music.md). Scroll over the red wheel to navigate, click to select and hold to go back. Space plays or pauses a track. See the [simulator guide](sim/README.md) for keyboard controls and WAV export.

## How the pieces fit

| Location | Responsibility |
|---|---|
| [src](src) | Shared `no_std` navigation, 128 × 32 monochrome display and signal generators |
| [sim](sim) | [Device rendering](docs/device.md), music library, Mac playback and WAV export |
| [board](board/README.md) | RK NanoD register definitions, linker assumptions and offline startup verification |
| [Research](docs/standalone.md) | Nano firmware comparison, hardware evidence and recovery questions |

Choose Waveform, Noise, Sweep or Stereo Check with the wheel. Start with low volume. The short button near the wheel or Space starts and stops playback. Press W to save a WAV without playing it. See [audio measurements and limits](docs/audio.md) for levels, duration and channel routing.

The original sine oscillator renders signed 16-bit mono samples at 48 kHz, with a peak of −20 dBFS and a frequency range of 20 Hz to 20 kHz. The build generates the quarter-wave lookup table on the host. Rendering uses integer math and no heap.

## What runs offline

The [embedded audio tests](docs/audio-hardware.md#embedded-software-checks) feed generated signals and fragmented WAV data into a mock stereo output. Hardware storage and analog output remain untested.

The [wheel and button decoder](docs/controls.md) converts simulated pin samples into menu events. The [OLED driver](docs/oled.md) sends those screens to a test transport for both page mappings found in 1.6.0. Run `cargo test -p echolab-board --test navigation` to check that scrolling, selecting and holding Back restores the same pixels.

The [1.6.0 board map](docs/board-map.md) traces GPIO2.15 to both the rotation sampler and a display startup pulse. Keep physical pin control disabled until the overlap is understood. The power button wiring and display profile also remain open. Battery savings have not been measured.

## First boot experiment

[EchoLab v0.0.1](docs/hello.md) displayed “Hello Joey” on a USB-powered HW 1.0.0 Nano on 2026-12-16. The offline verifier executes the linked Cortex-M3 program, reconstructs the OLED traffic and checks the application slot against the executable. The Mac music player and test instruments are separate from this experiment.

## Recovery status

After the Hello and interactive menu tests, the primary slot was restored from backup and both slots matched stock. The secondary slot was never written. See the [recovery evidence and read-only stock image checker](docs/recovery.md) for the known 1.6.0 and 3.0.0 files and the unresolved loader questions.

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
