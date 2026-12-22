# Player firmware naming

Build the Cortex-M3 player from the repository root with
[`scripts/player.sh`](../../scripts/player.sh). Use `build` for the
unified 192 KiB player binary used identically by the emulator and Echo Nano HW 1.0.0.
The linked executable is named `player` in
`target/player/thumbv7m-none-eabi/release/`. The Cargo feature `player` builds the
foreground path. The recipes use `audio-engine-output-irq` for IRQ output.

```sh
./scripts/player.sh build
./scripts/player.sh check
./scripts/player.sh bench-check
./scripts/player.sh path
```

Packaging writes `firmware/player.bin` and `firmware/opendac-player.elf`
(and the private `opendac-player.candidate` when local reference fixtures are present).
Keep `.candidate`, `--bench-gain` builds, and `opendac-player.replay.json` receipts private. See the
[offline recipe](../development/player-recipe.md) and [Loader verifier](../cleanup-loader.md).

New ELFs emit `PLAYER_*` linker markers. Offline readers still verify saved
ELFs with the original names and reject mixed marker families. The desktop
simulator accepts the new extensionless player and saved firmware files.

The unified Thumb layout passed the memory audit. The packager verified the
candidate against its linked ELF, and saved hardware
candidate/ELF pairs passed verification. The rebuilt and saved
ELFs passed offline replay of both pinned Loaders. The rebuilt payloads
differ from the saved bytes and stay within their original RX windows.
These results cover linked layout, USB descriptors and modeled Loader
handoff. Physical boot and analog output remain outside this validation.
