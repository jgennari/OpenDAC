# Nano bench deployment and recovery

Build the split [player firmware](firmware/hardware-player-build.md) for Echo Nano bench work. Keep the exact candidate and replay receipt, original slot backups, golden Live pair, saved rollback pair, Loader references and full slot readbacks local. Use the private two-module `.candidate` for bench installs. The public ODP1 `.bin` download is for the updated emulator.

Before any physical install, review the [recovery evidence and qualification gates](recovery.md#evidence-needed-to-revisit-the-decision). Confirm the unit and Loader transport, preserve the exact rollback inputs and both full original slot readbacks, and verify the intended primary and preserved secondary by full readback after any write. Keep headphones and speakers disconnected pending electrical qualification. The [v0.2.7 installation and rollback record](history/pinned-deploy.md) documents the retired installer and the observed HW 1.0.0 trials. Those trials establish evidence for the recorded images and unit.

After boot, follow the [unloaded playback routine](verification/nano-bench.md) and record the results using its report template. [Example hardware report](verification/v040-nano.md)

## Optional offline hardware qualification

Build and check the split player from the repository root. Use `bench-check`
to package a private candidate, verify it against its ELF and replay the
handoff with both saved NandBoot2 Loaders.

```sh
./scripts/player.sh build
./scripts/player.sh check
./scripts/player.sh bench-check
```

Keep the unstripped ELF and its sibling `cal.elf` for CAL symbol audits.
The Loader replay requires the [private split-slot reference files](development/split-slot.md#exact-offline-loader-replay).
It uses saved inputs and simulated devices. Physical Loader entry and
return, playback and measured analog output require separate evidence.

For a private receipt from the standard codec IRQ route 2 firmware
replays, use a staging path outside the active distribution. Keep the
receipt with its matching ELF and bundle manifest. Receipt creation and
reuse use Unix file permissions. [Firmware replay verifier](verification/hardware-replay.md)

```sh
elf="$(./scripts/player.sh path)"
mkdir -p target/bench-qualification
./scripts/bench-verify.sh replay --elf "$elf" \
  --receipt target/bench-qualification/opendac-player.replay.json
```

## Private gain-sweep build

Run `./scripts/build-dist.sh --verify` to build and verify the normal distribution. Build and check the opt-in split gain-sweep image with a separate Cargo target directory.

```sh
CARGO_TARGET_DIR=target/bench-gain ./scripts/player.sh build --bench-gain
CARGO_TARGET_DIR=target/bench-gain ./scripts/player.sh check --bench-gain
CARGO_TARGET_DIR=target/bench-gain ./scripts/player.sh bench-check --bench-gain
```

Keep the private gain-sweep ELF and candidate outside `target/dist/` and public release assets. The [bench gain record](history/bench-gain.md) describes the saved unloaded scope run.
