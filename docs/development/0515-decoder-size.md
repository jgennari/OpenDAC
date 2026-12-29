# v0.5.15 MP3 decoder size

The Thumb decoder already passed `-Oz` after `-Os` for its regular
translation units. Selecting `opt_level_str("z")` directly while keeping the
synthesis override produced a byte-identical ELF on macOS. Applying `-Oz`
to polyphase synthesis recovered 96 B on Linux and 76 B on macOS.

The player build now enables Clang C++ link-time optimization for the
size-optimized MP3 translation units. Polyphase synthesis remains a separate
`-O3` object. The recipe uses an explicit archiver override when set,
otherwise it tries the Rust toolchain's `llvm-ar` and then `llvm-ar` on
`PATH`. A custom Clang must emit LLVM bitcode compatible with Rust's linker,
and an archiver override must support that bitcode. Host replay builds use
their existing C++ optimization levels.

## Low RX before the 4 KiB proof page

Both builds used Rust 1.96.0. The Linux build ran in an Ubuntu 24.04 x86-64
container with Clang 18.1.3. macOS used Apple Clang 21.0.0 on arm64.

| Build recipe | Linux free | macOS free |
| --- | ---: | ---: |
| Baseline `437fff9` | 3,528 B | 4,640 B |
| Size optimization for synthesis | 3,624 B | 4,716 B |
| C++ LTO with size optimization for synthesis | 5,120 B | 5,756 B |
| C++ LTO with a separate `-O3` synthesis object | **5,000 B** | **5,652 B** |

Keeping the separate synthesis object recovers 1,472 B on Linux and
1,012 B on macOS. Linux has 904 B above the 4,096 B gate.

## Linked playback

```sh
./scripts/player.sh build
elf=$(./scripts/player.sh path)
cargo run --offline --locked -p opendac-xtask -- verify-memory "$elf" --profile player
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test dual_core --test nano_endurance -- --ignored linked_direct_mp3 \
  linked_mp3_rate_ linked_gapless_auto_advance_at_48k mixed_album_auto_advances_and_restarts \
  cross_folder_browse_during_playback_and_stop_restores_origin \
  usb_shutdown_near_eof_prevents_queue_advance
```

All 14 replays passed on each built ELF using the macOS simulator host.
They cover PCM, CRC fixture checksums, EOF, source underflow, gapless
I²S cadence, navigation and shutdown. The six host `mp3_decode` tests
also passed.

A temporary probe read retired PRF1 after EOF in the direct MP3 replays.
Peak decoder poll times are in modeled microseconds.

| Fixture | Linux baseline → candidate | macOS baseline → candidate |
| --- | ---: | ---: |
| 44.1 kHz VBR | 6,275 → 6,274 | 6,183 → 6,071 |
| CRC 128 kbps | 6,730 → 6,748 | 6,661 → 6,538 |
| CRC 192 kbps | 7,177 → 7,186 | 7,117 → 6,959 |

All six baseline and six candidate samples reported zero missed
deadlines. The Linux 192 kbps minimum ready audio moved from 115,714 to
114,263 modeled µs. The other five minimums stayed at 115,714 modeled µs.
Physical timing and analog output require separate measurements.
