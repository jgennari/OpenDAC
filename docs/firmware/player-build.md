# Player firmware naming

Build the Cortex-M3 player from the repository root with
[`scripts/player.sh`](../../scripts/player.sh). Use `virtual build` for the
152 KiB Virtual Nano image and `hardware build --elf-only` for the 192 KiB
physical player. The linked executable is named `player` in each recipe's
`thumbv7m-none-eabi/release/` directory. The Cargo feature `player` builds the
foreground path. The recipes use `audio-engine-output-irq` for IRQ output.

```sh
./scripts/player.sh virtual build
./scripts/player.sh hardware build --elf-only
./scripts/player.sh hardware check
```

Run the hardware check after packaging with
`cargo run --offline --locked -p opendac-xtask -- package-hardware ELF --output-dir target/player/hardware/package-output-irq`.
Packaging requires the local stock backup and writes `opendac-hardware.elf`
and `opendac-hardware.candidate`. Keep those files and the
`opendac-hardware.replay.json` receipt private. See the
[offline recipe](../development/player-recipe.md) and [Loader verifier](../cleanup-loader.md).

New ELFs emit `PLAYER_*` linker markers. Offline readers still verify saved
ELFs with the original names and reject mixed marker families. The desktop
simulator accepts the new extensionless player and saved firmware files.

Both Thumb layouts passed the memory audit. The packager verified the new
hardware candidate against its linked ELF, and both saved hardware
candidate/ELF pairs passed verification. The rebuilt and saved hardware
ELFs passed offline replay of both pinned Loaders. The rebuilt payloads
differ from the saved bytes and stay within their original RX windows.
These results cover linked layout, USB descriptors and modeled Loader
handoff. Physical boot and analog output remain outside this validation.
