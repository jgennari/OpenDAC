# Offline player recipe

Run [`scripts/player.sh`](../../scripts/player.sh) from the repository root. The wrapper runs
the Rust recipe with Cargo offline and locked. Build prerequisites are the Rust
`thumbv7m-none-eabi` target and a C++ cross-compiler with a compatible archiver
for MP3.

```sh
./scripts/player.sh build
./scripts/player.sh check
./scripts/player.sh bench-check
./scripts/player.sh path
```

`build` links the unified 192 KiB Cortex-M3 IRQ player under `target/player/thumbv7m-none-eabi/release/player`. The Thumb recipe uses size optimization (`z`) for both Rust packages. The board library switch from level 2 freed 1,536 bytes before the proof page on the v0.5.2 baseline with rustc 1.96.0. The MP3 kernel flags and 4 KiB reserve are unchanged. The exact same binary is used by the emulator (desktop and OpenDAC.io WebAssembly) and on Echo Nano HW 1.0.0.

`check` audits linked memory headroom and panic paths, checks the ELF against the verifier, retains the RX image in `target/firmware/`, runs board host tests, and executes linked simulator replays. It requires `flac` for the sustained replay and refreshes the desktop simulator after success unless `OPENDAC_REFRESH_SIM=0`.

`bench-check` runs the offline memory and panic checks, linked replays, and private offline Loader replay when local fixtures are present. Add `--bench-gain` to `build`, `check` or `bench-check` to compile or verify the opt-in unloaded scope gain-sweep build. See [bench deployment](../deploy.md#optional-offline-hardware-qualification) for the local replay prerequisites. These checks cover linked layout, candidate identity and modeled behavior. Physical playback and analog measurements require separate qualification.

Use `./scripts/player.sh path` to print the linked ELF location. `CARGO_TARGET_DIR` overrides the recipe's output directory, relative to the repository root if given as a relative path. Standalone simulator tests default to the standard player ELF and accept an explicit image through `NANO_RX`. Pass `--elf` to `opendac-xtask package-player` to package from a custom directory.
