# Nano bench deployment and recovery

The v1.0.0 [player download](https://github.com/jgennari/OpenDAC/releases/tag/v1.0.0) is an 11 MiB (11,534,336 byte) RKnanoFW application slot. Its SHA-256 must match the published sidecar and the payload in the ZIP. The same file boots in Virtual Nano. Earlier ODP1 images are for emulation only.

**Experimental hardware support applies only to Echo Nano HW 1.0.0.** The file requires a compatible Loader. It is neither a full flash backup nor a retail update. If you cannot verify Loader access and recovery for your unit, use Virtual Nano. A failed write or early crash can leave a device unusable. Loaded audio levels, battery cutoff and recovery from arbitrary crashes remain unverified. The firmware uses a [bench USB identity](history/menu.md).

Keep the original primary and secondary images, rollback inputs, Loader references and full readbacks private. Preserve the original secondary. Write only the primary slot and verify both complete readbacks before resetting. For rollback, restore the saved primary for that device and verify both slots again. A successful emulator boot alone cannot establish hardware compatibility.

Before any physical install, review the [recovery evidence and qualification gates](recovery.md#evidence-needed-to-revisit-the-decision). Confirm the unit and Loader transport, preserve the exact rollback inputs and both full original slot readbacks, and verify the intended primary and preserved secondary by full readback after any write. Keep headphones and speakers disconnected pending electrical qualification. The [v0.2.7 installation and rollback record](history/pinned-deploy.md) documents the retired installer and the observed HW 1.0.0 trials. Those trials establish evidence for the recorded images and unit.

After boot, follow the [unloaded playback routine](verification/nano-bench.md) and record the results using its report template. [Example hardware report](verification/v040-nano.md)

## Website first install and restore

The [OpenDAC.io](https://opendac.io/) installer has been tested in Chrome with a simulated USB Loader. Physical browser installation and recovery remain unverified. Desktop Chrome or Edge needs WebUSB, permission to claim the interface and a compatible OS driver. Stop if the Loader cannot be identified.

1. Check About for **HW 1.0.0 and stock SW 1.6.0**. Charge the Nano, empty the audio jack, eject both mounted drives, disconnect USB and power off. Connect only one Nano.
2. Select **Install on Nano**. With buttons up and wheel on the left, hold the right end of the rocker while plugging in USB. Release it and choose **Connect and back up**.
3. The page reads both slots twice. First install requires the recognized factory image in both. Save the private 22 MiB backup and select that file again. It contains the original primary and secondary slots in order, without the intervening gap. Store it with the device details.
4. Review both confirmations. Keep the page open and USB connected. The page rechecks the device, writes only the primary with its header last, then verifies both slots in full. Only the verified website release can be installed. Local imports run in the emulator.
5. After verification, choose **Restart Nano** and check the device screen. If still in Loader mode, follow the reconnect prompt for a second restart.

To restore, reopen the installer with the original backup from that unit. Restore requires the unchanged factory secondary and either the current website image or a recognized interrupted write of that image. Other versions and unknown contents are refused. If verification fails, preserve the backup and error details and consult [recovery](recovery.md) before attempting another write.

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
