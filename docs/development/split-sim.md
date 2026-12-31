# Split player imports in Virtual Nano

The release `.bin` contains a 16-byte ODP1 header, 224 KiB Core A image
and up to 48 KiB of CAL code. The [reader](../../src/player_image.rs) checks
the decoder length and both payload checksums before loading.

Import the Core A ELF through the desktop firmware picker or pass it to
`Nano::load`. The ELF keeps its single RX load at `0x03050000` and carries
the Core B decoder in a nonallocated `.cal_module` section. Desktop
validation and simulation use the same image reader. Unified ELFs, raw
RX and historical one-module slots are also supported.

The simulator reads the absolute symbols `__cal_module_load`,
`__cal_module_bytes`, `__cal_rx_source`, `__cal_rx_limit` and
`__cal_checksum`. It checks the catalog and retention bounds, section
length and the word-wise FNV-1a checksum before loading an embedded
companion. The checksum folds little-endian 32-bit words using the
[firmware guard](cap-core-guard.patch). An ELF with split metadata and
the section omitted boots with an empty handoff so the firmware can
exercise its missing-module path.

The firmware picker and `Nano::load` also accept a private two-module
`.candidate` with the canonical [split slot layout](split-slot.md).
The reader checks the exact slot size, full player RX, module descriptors,
section span, mirrored header and zero padding outside the payloads.
The companion descriptor records the 512-byte-aligned copy length, so
the simulator preloads that entire extent into the catalog. Verifying
the unpadded length, payload content and final sector padding requires
the matching ELF.

Before Core A executes Reset, the simulator supplies the module at
`0x03024000`, the beginning of the catalog. Firmware Reset copies it to
the retained SYSRAM range starting at `0x03044000`. The catalog can then
reuse the original region. Firmware prepares the execution copy in
HIGHRAM1 starting at `0x01028000` on playback startup. See the
[separate module patch](cap-core-separate-module.patch) for the handoff
and source aliases.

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
