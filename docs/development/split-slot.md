# Private split player slot

The split player ELF carries the decoder as a bound, non-allocated
`.cal_module` section. The player build seals a resident checksum over the
complete companion after linking. Module 0 stores the little-endian checksum
word immediately after the vectors at offset `0x400` (address `0x03050400`).
Use `player_image::verify_companion` to validate the two extracted payloads
before running Reset in a simulator. `nano::pack_elf(raw_elf, profile)` validates
the ELF and companion to produce a private `.candidate`. The hardware
packager writes the ELF and matching candidate together. Keep both in the
private packaging directory.

Module 0 retains the unified player's 224 KiB RX segment at `0x03050000`.
Its empty data descriptor still points to the player vectors, which the
Loader uses at handoff. Module 1 copies the companion from directly after
player RX at slot offset `0x038400` to `0x03024000`. The copy is exactly
96 KiB. CAL is zero-padded to 48 KiB. The linked `.core_a_extension`
segment begins at `0x03030000` and is zero-padded to 48 KiB. Resident Reset
checks these bytes before entering the foreground. The other module 1
descriptors are zero. The section spans both payloads and the header mirror begins at the
next 16 KiB boundary at or after the end of the section.

`nano::verify(candidate, raw_elf, profile)` compares the entire candidate
with the canonical slot built from the verified ELF. This checks both
payloads, descriptor sources and destinations, the section length, the
mirror, and all padding including bytes after the mirror. A split slot
requires its matching split ELF. A unified ELF continues to use the
one-module format.

## v1.1.0 bank balance

The pinned macOS build with Rust 1.96.0 and LLVM 22.1.2 moved PEQ preset
storage and wire-format code into the validated Core A extension. The
linker keeps the storage ownership transitions and audio service in their
existing sections.

| ELF measurement | 56/40 KiB baseline | 48/48 KiB split | With PEQ storage move |
| --- | ---: | ---: | ---: |
| Low RX free above the 4,096 B reserve | 944 B | 944 B | 6,912 B |
| Extension used | 38,960 B | 38,960 B | 44,932 B |
| Extension free | 2,000 B | 10,192 B | 4,220 B |
| CAL used | 45,128 B | 45,128 B | 45,128 B |
| Foreground arena free | 864 B | 864 B | 864 B |

The move gained 5,968 B of resident headroom. The 11 MiB slot format and
96 KiB companion delivery stay compatible with v1.0.x images. Virtual Nano
uses the extension load address for linked ELFs and loads the same
contiguous companion range for both slot formats.

See the [v1.1.0 digital Nano check](../verification/v110-nano.md) for physical slot readbacks, startup, playback and stack measurements.

## Exact offline Loader replay

Call `loader::verify_split(root, raw_elf, candidate)` with the saved
candidate bytes. It verifies those bytes against the ELF before executing
both pinned NandBoot2 fixtures. The default looks under `target/ref/` and
checks the installed reference identified by `target/usb/backup-path`.
Set `OPENDAC_LOADER_TEST_DATA` to a private directory containing the two
saved `ref/NANO_*.img.raw` files to use them directly.

Replay compares the exact candidate with the same RX packaged as a
unified slot. It checks the read requests, each companion sector's
destination, loaded resident and companion bytes, and accesses to the player and companion ranges. It verifies
VTOR, SP and the reset pointer. The verifier continues through resident Reset
and the first extension instruction, then injects damage into the loaded CAL,
padding and extension bytes to check the stock Loader request. This is an offline
model. Physical boot, playback and analog
output still require separate verification. [Loader experiment and measured offsets](cap-loader.md)

Run the format regression test with:

```sh
cargo test --locked -p opendac-xtask --lib split_slot_uses_canonical_descriptors
```

Run the exact replay test with a linked split ELF and the private fixtures:

```sh
OPENDAC_LOADER_TEST_DATA=/absolute/path/to/private/data \
OPENDAC_LOADER_TEST_ELF=/absolute/path/to/split/opendac-player.elf \
  cargo test --locked -p opendac-xtask --lib \
  exact_split_saved_loader_references -- --ignored
```
