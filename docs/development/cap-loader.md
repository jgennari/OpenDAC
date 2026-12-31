# Offline catalog preload through NandBoot2

Both saved NandBoot2 fixtures loaded a second module containing 96 KiB of
synthetic data at `0x03024000` before handing off to the unchanged player.
The decoded SW 1.4.0 and SW 1.5.0 fixtures have the same pinned digest and
represent one loader implementation. [Fixture provenance and replay model](../history/loader-compat.md)

## Reproduce

Run from the experiment worktree with Cargo's dependencies already cached. Use
absolute paths for the read-only fixture directory and a linked 224 KiB player
ELF. The fixture directory must contain the two saved `ref/NANO_*.img.raw` files.

```sh
OPENDAC_LOADER_TEST_DATA=/absolute/path/to/private/target \
OPENDAC_LOADER_TEST_ELF=/absolute/path/to/opendac-player.elf \
  cargo test --offline --locked -p opendac-xtask --lib \
  catalog_preload_saved_loader_references -- --ignored --nocapture
```

The [test](../../xtask/src/loader/cap_loader.rs) runs the saved loader bytes
through the Rust Thumb interpreter. Each run compares a canonical single-module
slot with a two-module slot assembled in memory. The experiment keeps module 0's
descriptor and RX bytes, appends the catalog in module 1's first copy descriptor,
sets the module count to two, and updates the section length and header mirror.
Module 0's empty data descriptor still points at the player vectors. Module 1's
other copy and BSS lengths are zero. The existing production verifier rejects
the experimental slot. The test writes no slot file.

## Saved replay evidence

Slot byte ranges are half-open. Player RX occupies `[0x000400, 0x038400)`, the
catalog payload occupies `[0x038400, 0x050400)`, and the header mirror starts at
`0x054000`. The new descriptor requests `(0x038400, 98304, 0x03024000)` as
source offset, byte count and destination. The replay asserts each of the 192
sector-hook writes, from source sectors `0x1c2` through `0x281`, lands at the
matching offset in `[0x03024000, 0x0303c000)`. No replayed CPU read, CPU write,
or other sector write touches the catalog reservation. Its upper 32 KiB is
untouched. The payload sits above the codec workspace and below both the
relocated loader and player RX at `[0x03050000, 0x03088000)`.

| Saved fixture | Baseline sectors | Preload sectors | VTOR | SP | Reset pointer | PC after BX |
| --- | ---: | ---: | --- | --- | --- | --- |
| SW 1.4.0 `20260623_1024` | 451 | 643 | `0x03050000` | `0x03004000` | `0x03050461` | `0x03050460` |
| SW 1.5.0 `20260714_1725` | 451 | 643 | `0x03050000` | `0x03004000` | `0x03050461` | `0x03050460` |

Both runs matched every loaded player byte, including the entire vector table,
and the baseline RX access trace. Both matched every catalog byte against the
deterministic xorshift32 payload. The read trace differs only in the header
mirror offset and module 1's new copy request.

| Verified bytes | SHA-256 |
| --- | --- |
| Player RX, 229,376 bytes | `45597a3ae11f3e97d89888879d71cd507f0fd02815e4c4e5d50107c2e0eb1c99` |
| Catalog payload, 98,304 bytes | `080c97ce148b517406e0143d4961361bf548f31af9f0895ec047a6aa5b42959e` |

The replay supplies modeled sector reads and stops before the first player
instruction. The evidence covers RAM at handoff. See the [separate physical probe](cap-hardware.md) for evidence after Reset on one Nano.

## Actual split decoder replay

For the [separate decoder experiment](cap-core.md#separate-module-handoff-in-the-simulator)
use the same test command with `OPENDAC_LOADER_TEST_ELF` set to the split
Core A ELF and `OPENDAC_LOADER_TEST_CAL` set to the separate decoder binary.
This case pins the decoder and accepts the measured unguarded and guarded player digests. It pads the 39,380-byte decoder with
44 zero bytes to 77 sectors. Both saved fixtures loaded all bytes into
`0x03024000`, checked against the decoder input, and reached `0x0305044c`
with 528 total sectors, SP `0x03004000` and VTOR `0x03050000`. The player
retained its 224 KiB segment. The separate simulator test picks up at Reset.
The unguarded build leaves 40,732 bytes above the reserve, a 36,688-byte improvement over
the optimized unified build. Neither run qualifies the split image for
installation. The ordinary verifier still rejects the experimental format.
