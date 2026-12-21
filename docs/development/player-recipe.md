# Offline player recipe

Run [`scripts/player.sh`](../../scripts/player.sh) from the repository root. The wrapper runs
the Rust recipe with Cargo offline and locked. Build prerequisites are the Rust
`thumbv7m-none-eabi` target and a C++ cross-compiler with a compatible archiver
for MP3.

```sh
./scripts/player.sh virtual build
OPENDAC_REFRESH_SIM=0 ./scripts/player.sh virtual check
./scripts/player.sh hardware build --elf-only
./scripts/player.sh hardware
./scripts/player.sh hardware check
./scripts/player.sh hardware bench-check
```

Virtual builds link a 152 KiB RX image under `target/player/virtual/` for
Virtual Nano. The check audits linked memory, retains the RX in
`target/firmware/`, and runs board tests and linked simulator replays. It
requires `flac` for the sustained replay and refreshes the desktop simulator
after success unless `OPENDAC_REFRESH_SIM=0`.

Hardware builds link a 192 KiB RX image under `target/player/hardware/`. The
standard build uses codec IRQ route 2.
`hardware` defaults to `build` and uses the saved stock backup pointer in
`target/usb/backup-path` to produce and verify the private ELF and candidate
in `package-output-irq/`. CI uses `build --elf-only`, which requires only the
compiler inputs. Add `--bench-gain` to `build`, `check` or `bench-check` to use
the separate gain build and `package-bench-gain/` pair. `check` reads the saved
pair and `bench-check` adds the pinned offline Loader replay for that ELF.
See [bench deployment](../deploy.md#optional-offline-hardware-qualification) for
the local replay prerequisites. These checks cover linked layout, candidate
identity and modeled behavior. Physical playback and analog measurements
require separate qualification.

Use `./scripts/player.sh virtual path` or `./scripts/player.sh hardware path`
to print the linked ELF location. `CARGO_TARGET_DIR` overrides the recipe's
output directory, relative to the repository root if given as a relative
path. Standalone simulator tests default to the standard Virtual Nano ELF and
accept an explicit image through `NANO_RX`. Pass `--elf` to
`opendac-xtask package-player` to package from a custom directory.

Before the Cargo package rename, both standard recipes produced byte-for-byte
matches with the saved baseline. After the rename, both Thumb ELFs passed
memory qualification. The rebuilt Virtual Nano RX has a new checksum, and
packaging the saved ELF still reproduces the saved RX byte for byte.
