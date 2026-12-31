# FAT and library code size

The macOS arm64 player recovered **360 bytes of low RX** against `e428426`. The linked image has **5,128 bytes free** before the boot-proof page, of which **1,032 bytes** are available above the 4,096-byte reserve. The image still occupies a 229,376-byte RX window.

| Experiment | Low RX end | Free before high page | Recovered from preceding build |
| --- | --- | ---: | ---: |
| Clean baseline | `0x03085d60` | 4,768 B | |
| Shared FAT file polling | `0x03085c50` | 5,040 B | 272 B |
| Shared FAT polling and catalog probing | `0x03085bf8` | 5,128 B | 88 B |

The FAT cursor used separate compiled copies of its state machine for ordinary and cached FAT links. Both paths now call one polling body and choose the cache only when following a link. The media check still precedes use of either cache, and each poll still performs at most one sector transfer.

Catalog admission, cached-track lookup and snapshot validation now share the same cluster hash probe. Admission still services audio on each occupied bucket. Snapshot validation still rejects duplicate clusters before publishing a loaded catalog. Reconciliation keeps the direct insertion loop for already-verified unique tracks and shares the initial bucket calculation. The persisted snapshot format and write ordering are unchanged. FAT extent preflight and the catalog serializer cover different checks. The 2,264-byte linked `cache_file` body remained the same size.

## Verification

Built with Rust 1.96.0 and Apple Clang 21.0.0 using `./scripts/player.sh build`. Ran `target/debug/opendac-xtask verify-memory target/player/thumbv7m-none-eabi/release/player` on the optimized ELF and the same verifier on the saved baseline. The 360-byte difference is in linked `.text` and the 4,096-byte reserve still passes.

Targeted `opendac-board` tests passed with `audio-engine-output-irq`, including 19 FAT unit tests, 18 library unit tests and 48 integration tests across `fat_cache`, `fat_library` and `library_player`. The four `fat_library` integration tests also passed with default features.

The linked Virtual Nano test `eject_during_flac_play_and_reinsert` passed against the optimized ELF. Linux size, physical playback deadlines and hardware stack high-water remain unmeasured here.
