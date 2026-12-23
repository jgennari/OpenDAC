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

## Image savings

The [size report](../verification/metrics.md) compares each build with
the tagged release. To isolate this sprint, the following local builds
used the same Apple Silicon host, Rust 1.96.0 and Thumb player recipe
except for the changes shown. Sizes are bytes.

| Link | Code | Constants | Free before startup page |
| --- | ---: | ---: | ---: |
| Published v0.5.6 CI baseline | 163,286 | 23,892 | 4,292 |
| Local sprint start `c0756ae` | 162,218 | 23,892 | 5,360 |
| Derive MP3 short windows `6d4c83c` | 162,206 | 23,424 | 5,840 |
| Rejected experiment with two-instruction tail merging | 162,138 | 23,424 | 5,908 |

The sprint recovered **480 bytes** locally, 12 from instructions and
468 from constants. The initial 1,068-byte difference from CI predates
this work. Compiler and host differences affect the comparison. The
192 KiB slot, 4 KiB startup proof, 4 KiB minimum free-space check and
RAM allocations are unchanged.

The [MP3 decoder](../../board/vendor/pvmp3/README.md) previously stored
117 reciprocals of widths already encoded in the band boundaries. The
[new tests](../../board/tests/mp3_decode.rs) compare the bounded window
selection with the old arithmetic and check decoded PCM and FIFO words.
The [player recipe](../../xtask/src/player.rs) keeps the existing compiler
settings. An extra machine outlining pass failed linked boot. Lowering
the tail merge minimum to two instructions saved 68 more bytes but the
[album replay](../../sim/tests/nano_endurance.rs) reported AUDIO ERROR
on its second pass with the codec power-down completion signal suppressed.
The baseline and MP3-only builds passed both album passes.

## Integrated linked simulator results

The optimized link passed all five session and crash tests, including
preservation of both intervals at every checkpoint and blocked reuse
after failed DMA retirement. Six [dual-core tests](../../sim/tests/dual_core.rs)
passed for startup failures, malformed FLAC, 48/88.2/96 kHz FLAC,
44.1 kHz MP3 and pause, browser return and restart. The [USB DAC
replay](../../sim/tests/nano.rs) passed digital PCM and screen checks.
These tests provide no new physical Nano or analog measurements.
