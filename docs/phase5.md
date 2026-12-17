# Phase 5 offline integration

The standalone UI and simulator open silently to Music, with Folders highlighted. The board player model uses the same UI for folder browsing, album and artist navigation, track selection, and playback controls. Folder traversal can reveal the first track before indexing completes. The captured list determines playback order when the browser moves or the index changes. See [simulator Music](music.md), [board player integration](board-library.md#standalone-player), and [WAV INFO and limits](music-index.md).

## Offline verification

- `cargo test --workspace --offline --locked` passed in the merged workspace with 401 tests and 2 ignored hardware round-trip tests. The headless OLED smoke command also produced a 128 × 32 PNG. Host coverage includes the headless Music flow, playback with modeled output, controls and cursor restoration, bounded tag parsing, FAT cycles, and card replacement.
- Formatting, strict workspace Clippy with all targets and all profiles in `scripts/lint-board.sh` passed after integration. The fixed-size queue snapshot has a local exception for `large_enum_variant` because the board has no heap.
- The optimized 4,096-entry fragmented FAT fixture made its first entry available after 2 sector reads and completed after 768. Opening the selected WAV by its entry reached the first PCM in 2 additional reads, compared with 16,642 for the eager diagnostic path on the same large fixture. These are synthetic host measurements. [Fixture and tests](../board/tests/fat_phase5.rs)
- Both embedded libraries compiled for `thumbv7m-none-eabi` with Rust 1.96.0. The size-optimized Thumb images below linked with LTO. The spans include alignment padding and exclude non-loadable ELF metadata.

| Diagnostic build | Loaded span | Remaining image space |
| --- | ---: | ---: |
| Legacy menu, 16 KiB, CI `s` profile | 15,004 bytes | 1,380 bytes |
| Phase 4 Live Bench, 32 KiB, `z` profile | 30,068 bytes | 2,700 bytes |
| Phase 4 Live Bench64, `z` profile | 30,472 bytes before the proof page | 30,968 bytes before the 4 KiB proof page |

The 64 KiB build also contains the separate 4 KiB proof page. These are offline linker and size checks. Python Unicorn and pyelftools were unavailable for runtime emulation. See the earlier [Phase 4 offline Bench evidence](bench.md#phase-4-offline-evidence) and [firmware size history](firmware-size.md#64-kib-hardware-trial).

## Remaining gates

- Fit the standalone image and peak RAM with SD, PCM buffers, Live, display, and measured stack use. The [Thumb player budget](player-budget.md#cortex-m3-memory-and-library-capacity-5c) records the current object-storage and placement constraints.
- On the Nano, measure cold browse and first PCM, stop and refill latency, and underruns under OLED and Live load. Demonstrate pause, resume, skip, automatic advance, corrupt-input recovery, and card removal and reinsertion. Use the [read-only SD interface](sd.md), [FAT scheduler and bounds](fat.md#scheduling-a-browser), and [Phase 4 buffered qualification](stream.md#phase-4-buffered-qualification).
- The board candidate targets 48 kHz stereo PCM16 WAV. FLAC and MP3 are desktop formats. See the [codec budget and decision](player-budget.md#offline-codec-comparison-5d) and the [Phase 5 completion criteria](../ROADMAP.md#5-make-music-the-default-experience--offline-components-available).
