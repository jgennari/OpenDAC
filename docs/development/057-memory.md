# v0.5.7 player memory investigation

## SYSRAM0 ownership

The two intervals have different handoff histories. Neither contributes
to the player RAM budget.

| Half-open interval | Bytes | Evidence and decision |
| --- | ---: | --- |
| `0x0300b000..0x03010000` | 20,480 | The emergency stack grows down from the first address. The [saved Loader replay](cache-20k-handoff.md) wrote stock data here but left the OpenDAC handoff untouched. Keep the linker reservation and the bank clock. |
| `0x03021c00..0x03050000` | 189,440 | Begins after the FAT cache and ends at the RX vectors. The first 1,024 bytes are in the last rounded codec replay page. Recorded stock data starts at `0x03022fc8`, just 4,040 bytes beyond that page. The [offline verifier](../../xtask/src/memory.rs) checks this boundary. No continuous 185 KiB allocation is justified. |

The [linked session](../../sim/src/nano/session_tests.rs) seeds every
aligned word in both ranges with the complement of its address. It checks
those values across startup, Music, USB File, USB DAC and return to Music.
The [panic replay](../../sim/src/nano/crash_tests.rs) checks playback,
panic and a warm restart with retained contents. These checks catch
persistent changes, including writes of zero. They cannot exclude reads,
temporary writes restored before a checkpoint, aliasing on silicon or
activity before the simulated entry point.

Reproduce from the repository root with Rust 1.96.0 and the Thumb target.

```sh
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release \
  -p opendac-sim --lib -- --ignored linked_music_usb_file linked_crash
```

Before allocating either interval, establish ownership independently on
HW 1.0.0 across battery cold boot, Loader return and recovery. Follow the
[recovery gates](../recovery.md) and first identify live stack, Loader,
DMA and retained crash data from read-only observations. A destructive
pattern test could corrupt the very state under investigation.

See also the [Core B copy experiment](057-coreb.md) and
[buffer handoffs](057-lifetimes.md).
