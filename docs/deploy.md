# Nano bench deployment and recovery

Build the unified [player firmware](firmware/hardware-player-build.md) for Echo Nano bench work. Keep the exact candidate and replay receipt, original slot backups, golden Live pair, saved rollback pair, Loader references and full slot readbacks local. The public raw `.bin` download is for emulator use only until v1.0.0 hardware qualification.

Before any physical install, review the [recovery evidence and qualification gates](recovery.md#evidence-needed-to-revisit-the-decision). Confirm the unit and Loader transport, preserve the exact rollback inputs and both full original slot readbacks, and verify the intended primary and preserved secondary by full readback after any write. Keep headphones and speakers disconnected pending electrical qualification. The [v0.2.7 installation and rollback record](history/pinned-deploy.md) documents the retired installer and the observed HW 1.0.0 trials. Those trials establish evidence for the recorded images and unit.

After boot, follow the [unloaded playback routine](verification/nano-bench.md) and record the results using its report template. [Example hardware report](verification/v040-nano.md)

## Optional offline hardware qualification

Run the Rust verifiers on the exact unstripped player ELF you intend to qualify. Give the receipt a staging path outside the active distribution.

```sh
elf="$(./scripts/player.sh path)"
mkdir -p target/bench-qualification
./scripts/bench-verify.sh loader --elf "$elf"
./scripts/bench-verify.sh replay --elf "$elf" \
  --receipt target/bench-qualification/opendac-player.replay.json
```

The [Loader verifier](cleanup-loader.md) checks the installed reference and replays the saved NandBoot2 fixtures to Reset. It reads private `ref/` and `usb/` inputs below the current checkout's `target/` by default. Set `BENCH_DATA_DIR` to use another local directory with that structure. The [firmware replay verifier](verification/hardware-replay.md) runs four linked checks on the standard codec IRQ route 2 build and writes a private receipt after they pass. Keep the receipt with its matching ELF and bundle manifest. Receipt creation and reuse use Unix file permissions.

Exit 77 means prerequisites were unavailable. A rejected input or failed replay exits with an error. The checks run offline using saved inputs and simulated devices. Physical Loader entry and return, playback and measured analog output require separate evidence.

## Private gain-sweep build

Run `./scripts/build-dist.sh --verify` to build and verify the normal distribution. Build and check the opt-in gain-sweep image with a separate Cargo target directory.

```sh
CARGO_TARGET_DIR=target/bench-gain ./scripts/player.sh build --bench-gain
CARGO_TARGET_DIR=target/bench-gain ./scripts/player.sh check --bench-gain
```

Keep the private gain-sweep ELF and candidate outside `target/dist/` and public release assets. The [bench gain record](history/bench-gain.md) describes the saved unloaded scope run.
