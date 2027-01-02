# Split player imports in Virtual Nano

Import the Core A ELF or [split player slot](split-slot.md) through the
desktop firmware picker or pass it to `Nano::load`. The paired ELF has
two RX loads and carries the Core B decoder in a nonallocated `.cal_module`
section. Virtual Nano checks the load mappings, CAL bounds and companion
checksum. The v1.1.0 layout has 48 KiB for CAL at `0x03024000` and 48 KiB
for the Core A extension at `0x03030000`. The reader also accepts v1.0.x
paired ELFs with the 56/40 KiB boundary.

The slot reader validates the exact slot size, full resident RX, module
descriptors, section span, mirrored header and zero padding outside the
payloads. Primary slots and full-size ODP1 companions deliver the same
contiguous 96 KiB range for either boundary. Resident Reset checks the
complete companion before entering the extension. On playback startup the
guest stages the linked CAL bytes in HIGHRAM1 at `0x01028000`. The mount
catalog has its own HIGHRAM1 range at `0x0103f000`.

Virtual Nano also accepts unified ELFs, raw RX, historical one-module
slots and earlier [ODP1 downloads](../../src/player_image.rs). Older
split images with a smaller companion use the SYSRAM0 catalog as their
handoff area. Their Reset copies CAL into retained SYSRAM0 before
reclaiming the catalog. An older ELF with the split metadata and the
module section omitted can exercise the guest's missing-module path.

Run the synthetic ELF and slot checks without a linked player.

```sh
cargo test --offline --locked -p opendac-sim --lib nano::image::tests
```

With a guarded split player built, point `NANO_RX` at its Core A ELF.
Keep the companion's symbol file, `cal.elf`, next to it for the CAL panic
replay. The linked tests check the reset and playback copies, MP3 and
FLAC reference output across same-boot restarts and an interrupted
play, and silent retirement with a missing module or three single-bit
defects injected into the Loader copy in RAM.

```sh
NANO_RX="$split_elf" cargo test --offline --locked --release -p opendac-sim \
  --test dual_core -- --ignored linked_separate_cal_module
NANO_RX="$split_elf" cargo test --offline --locked --release -p opendac-sim \
  --lib -- --ignored linked_core_b_serves_requests_and_publishes_pcm \
  linked_crash_cal_panic_notifies_core_a_without_touching_core_a_state
```

These checks begin at the virtual Loader handoff and observe simulated
digital playback.
