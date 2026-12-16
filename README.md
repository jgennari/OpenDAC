# EchoLab

Rust audio tools and firmware experiments for the FiiO Snowsky Echo Nano.

The first module is a no_std sine oscillator for 48 kHz audio. It renders signed
16-bit mono samples at −20 dBFS peak from 20 Hz through 20 kHz. The host build
generates a quarter-wave lookup table. Rendering uses integer math and no heap.

## Development

```sh
rustup target add thumbv7m-none-eabi
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release --target thumbv7m-none-eabi
```

Generate a five-second 1 kHz reference WAV on a computer with FFmpeg installed.

```sh
cargo run --example tone | ffmpeg -f s16le -ar 48000 -ac 1 -i - tone.wav
```

Start with low playback volume. Digital amplitude alone does not determine listening level.

## Device work

The Cortex-M3 build matches the instruction set used by
[NaniteCFW](https://github.com/maaraneasi/nanitecfw/blob/main/tools/build_blob.sh).
It produces a Rust library only. No firmware image or device integration exists yet.

- Confirm the player's installed version and map the audio buffer interface before integrating the oscillator. Keep firmware images local.
- Add muted startup, ramps, sweeps, colored noise, channel and polarity tests.
- Prototype wheel click to select and hold to return, with predictable list history and a separate power gesture.
- Measure runtime with configurable OLED dimming and always-on display.

See the [standalone firmware feasibility study](docs/standalone.md) for Nano-specific evidence, recovery questions and the proposed bring-up sequence.
