# Pinned DMA64 diagnostic and exact player restore

The DMA64 monitor is a historical image. These procedures apply to an existing saved monitor candidate, ELF and matching host renderer. The current tree builds the two players. Keep the pinned monitor documents and assets for the saved verification and rollback chain. [Build map](build-map.md)

The DMA64 monitor captures DMA1 and Core B CAL1 at boot, before menu peripheral setup. The transport uses Live DMA opcode `0x10` and CAL opcode `0x14`. `scripts/cal_handoff.py` collects the two CAL1 pages or decodes a saved capture with `--replay`. The deployment postcheck saves the Loader-reset capture in `health.json`. The capture reads inherited DMA and Core B state with audio initialization disabled. The monitor's RX64 RAM result of zero denotes untouched scratch.

The player reference is the pair in `target/hires/install.sh`. Its installed readback is `target/deploy/slots-kjgptr6b/after-0.bin`, with verified primary SHA-256 `dfd4da471f107f97b05361520b41e61066e8bb7d79f629d71acd68970db5bdba`. That readback and candidate are byte-identical. The paired secondary has the stock 1.6.0 SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. The saved player showed DAC ID `43 13 10`, audio available, Home `584c2f94` and the full RX152 startup proof.

## Offline verification

The first command uses the verified CAL-capable build staged in a fresh, local directory. Run the commands from the repository root. The pinned check modes read existing artifacts and use temporary staging. They leave the deploy lock, primary record and candidate files untouched. The forward check requires the deploy record to identify the saved player. Use the restore check when the deploy record identifies the monitor.

```sh
dma_dir=target/exp-diagnostic-deploy/verified.YC6xdcZV
dma_sha=082dafce795df66c8c9a218a4cb356a31f3210fd8bdbeeb3354090ac14adc5e1
player_sha=dfd4da471f107f97b05361520b41e61066e8bb7d79f629d71acd68970db5bdba

dma_check() {
  ./scripts/deploy.sh "$@" \
    --candidate "$dma_dir/dma64.candidate" --candidate-sha256 "$dma_sha" \
    --elf "$dma_dir/dma64.elf" \
    --elf-sha256 a124de41c399ff11d592427d0ebc9d3bac2a888554efb0f085750837293b05ec \
    --host-menu "$dma_dir/host-menu" \
    --host-menu-sha256 b2dc6f20f5abe8f4e1a0066bb588b5bbfd0ed6e33372f5ce30cb5d70759c5af3 \
    --readbacks target/deploy/slots-kjgptr6b --primary-sha256 "$player_sha"
}

dma_check check-dma64-pinned
target/usb/env/bin/python -B -m unittest discover -s scripts -p test_deploy.py
```

The pinned DMA check verifies the canonical 64 KiB slot against the pinned ARM ELF, replays both local NandBoot2 fixtures and verifies DMA1, CAL1, the RX64 high page, the menu and Loader acknowledgement in Unicorn. The restore offline check runs the full player preflight, including the memory audit, NandBoot2 replay and the existing audio, Stop and USB replays. The tests exercise both directions end to end against in-memory flash and reject mismatched identity, health, slot images and rollback preimages.

```sh
monitor_readbacks=target/deploy/slots-pwxesbzk
player_check() {
  ./scripts/deploy.sh "$@" \
    --candidate target/v02-049f2572372e7c.candidate --candidate-sha256 "$player_sha" \
    --elf target/v02-049f2572372e7c.elf \
    --elf-sha256 049f2572372e7cc825e446f0192bee229bb570ef0f37f8d718847677648be0d2 \
    --readbacks "$monitor_readbacks" --primary-sha256 "$dma_sha"
}

player_check check-restore-player
```

The recorded `a124de41…` ELF predates active CALB probing. It passed passive DMA1/CAL1, RX64, and Loader checks, then refused the active CALB request in both the original and current verifiers. A later saved CAL-capable monitor passed the active replay. The pinned deployment gate still requires active proof where a CAL transition depends on it. Preserve each artifact with its original evidence and pins.

## Bench commands

Use the current port location and Live IORegistry entry for each direction. The registry entry must be refreshed after a reboot. The player must be at its audio-available Home screen for DMA64 install. Keep the monitor at Home before starting the restore. Both live commands rerun their offline preflight under the deploy lock and check the source handshake before they ask the device to enter Loader. DMA64 install checks for Python hidapi in the interpreter used by `scripts/deploy.sh` before opening USB. Supply hidapi to that interpreter before installing. This bench used a Python 3.12 hidapi module on PYTHONPATH.

```sh
# Set location_id and player_registry_id from the current player enumeration.
dma_check install-dma64 --location-id "$location_id" --registry-id "$player_registry_id"

# Set monitor_readbacks to the printed Readbacks directory for this install.
# Set monitor_registry_id from the monitor's new Live enumeration.
player_check restore-player --location-id "$location_id" --registry-id "$monitor_registry_id"
```

In Loader, each direction reads both current slots before writing and permits only the pinned primary and stock secondary. It modifies only the primary and verifies both full slot readbacks after the write. Restore additionally verifies that the supplied player is the DMA64 installation's saved `before-0.bin`, and checks its saved stock secondary from both sides of that installation.

The monitor postcheck requires Home `08f4a2f9`, absent DAC ID, audio unavailable, the RX64 checksum and code with zero RAM proof, two identical DMA1 reads and a valid CAL1 capture. The pinned check verifies this Home checksum against the renderer, and Unicorn verifies the firmware mirror byte for byte. The restore precheck requires the same monitor health, size proof and stable DMA1 readings. The player postcheck requires the saved player's Home checksum, DAC ID, audio-available flag and RX152 proof. `verified-primary` records verified slot bytes, and `health.json` records the successful postboot checks. A boot or HID failure can occur after the slot digest has been recorded.

## HW 1.0.0 round trip

The USB Loader diagnostic install (`slots-pwxesbzk`) and player restore (`slots-gwkzt7hn`) each verified both full slots. The first postboot check expected an obsolete monitor Home checksum. The pinned host renderer and the actual monitor both returned `08f4a2f9`. After correcting the expectation, the monitor health, RX64 and repeated DMA1 checks passed. Two CAL1 reads matched the [USB capture](cal-handoff.md#usb-loader-result-on-hw-100).

Both restored slots matched their pre-diagnostic bytes exactly. The player reported Home `584c2f94`, DAC ID `43 13 10`, flags 2 and the full RX152 proof. No audio playback was attempted. Battery cold boot, Core B execution, SRAM ownership, DMA visibility, wire timing and sustained native playback remain unverified.
