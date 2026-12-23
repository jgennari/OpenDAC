# Echo Nano memory map

OpenDAC v0.5.5 on Echo Nano HW 1.0.0 has **5,772 bytes (5.6 KiB) left for code and constants** in its current 192 KiB image. The chip has **1 MiB of SRAM** in five banks. A larger music cache and a new menu draw on different parts of that budget.

This snapshot uses the verified, clean player build at `ffade60`. The sizes below describe linked sections and reserved address ranges. They don't measure peak usage on a running device. One KiB is 1,024 bytes.

## From power-on to playback

1. The chip starts in 16 KiB of factory boot ROM. The loader copies the player from persistent flash into SRAM, where Core A runs it.
2. Core A copies 188 KiB of that image into a separate RAM bank for Core B, the audio decoding worker. The 4 KiB startup proof stays on Core A.
3. During playback the player reads chunks of a song from microSD into a circular buffer. The decoder turns compressed audio into PCM samples. Small PCM buffers feed the audio output while the next samples are prepared.
4. Flash and microSD retain their contents when power is removed. The player rebuilds its working state in SRAM at startup.

The [bench recovery record](../recovery.md) reports 983,040 sectors, or **480 MiB visible to the loader** assuming 512-byte sectors. Two 11 MiB application slots were read back. Each slot is a container with headers and padding. The 192 KiB player occupies about 1.7% of one slot. The remaining 458 MiB outside those slots is unaccounted for here. Raw flash capacity and free space are unconfirmed.

## Where the 1 MiB goes

| SRAM bank | Capacity | Player use |
| --- | ---: | --- |
| SYSRAM0 | 320 KiB | Core A stacks, scratch, audio and filesystem buffers |
| SYSRAM1 | 256 KiB | 192 KiB player image and 64 KiB loader margin |
| HIGHRAM0 | 128 KiB | Core B reserves 53 KiB for vectors (4), stack (8), shared messages and context (4), and decoder workspace (37) |
| HIGHRAM1 | 256 KiB | Core B's 188 KiB executable copy starts 64 KiB into the bank, leaving 4 KiB above it |
| PMUSRAM | 64 KiB | Separate low-power bank, outside the player budget |

Bank sizes follow [RKNanoD TRM, Table 12-1](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=261). See the [layout constants](../../src/nano_layout/mod.rs), [linker script](../../board/player.ld) and [Core B reservations](../../board/src/decode_core/hardware.rs). Gaps require ownership, power and clock checks before reuse.

## Core A working memory

| SYSRAM0 start | KiB | Purpose |
| --- | ---: | --- |
| `0x03000000` | 12 | Below the player stack, ownership unconfirmed |
| `0x03003000` | 4 | Startup and interrupt stack |
| `0x03004000` | 16 | Scratch, temporary space reused after startup |
| `0x03008000` | 8 | Application stack for calls, local variables and player state |
| `0x0300a000` | 4 | Crash record and emergency stack |
| `0x0300b000` | 20 | Explicitly reserved, [physical ownership unresolved](../development/player-recipe.md#player-memory) |
| `0x03010000` | 37 | Codec frame workspace |
| `0x03019400` | 32 | Compressed audio read-ahead |
| `0x03021400` | 2 | FAT filesystem buffers |
| `0x03021c00` | 185 | Outside the allocations above, availability unconfirmed |

Count shared space once. Startup tests use all 16 KiB of scratch. Later, scratch includes 2 KiB of PCM buffers, 4,064 bytes of listing cache and a 32-byte diagnostic marker. [USB file mode](../verification/session.md) reuses 2 KiB of the codec workspace after playback stops. Core B's separate 37 KiB workspace holds either FLAC or MP3 decoder state.

## What fits in the player image

| Linked contents | Bytes |
| --- | ---: |
| Interrupt vectors | 1,024 |
| Instructions (`.text`) | 161,430 |
| Constants and lookup tables (`.rodata`) | 24,268 |
| ARM exception index and alignment | 18 |
| Gap before the fixed startup page | **5,772** |
| Startup proof (`.high_page`) | 4,096 |
| **Total** | **196,608** |

The binary stays the same size as code grows. Track the gap before the proof page to see how much room remains. Expanding the image would require reviewing both the [loader margin](firmware-size.md) and Core B's copy.

### Approximate feature costs

These are instruction bytes grouped by symbol name, rounded to KiB. Inlining and shared functions affect attribution. Removing a feature may save a different amount. The table excludes read-only data such as MP3 lookup tables.

| Feature | Symbol groups | KiB |
| --- | --- | ---: |
| MP3 | `opendac_board::mp3`, `pvmp3*` | 21.2 |
| UI and rendering | `opendac::ui` | 20.5 |
| Library and browsing | `opendac_board::library` | 17.9 |
| Playback and output | `player::native`, `player::native_output` | 17.7 |
| Device and mode control | `player::device` | 13.9 |
| Media coordination | `player::media` | 8.4 |
| DAC control | `player::dac_control` | 8.3 |
| Filesystem and card | `opendac_board::fat`, `opendac_board::sd` | 7.0 |
| USB | `player::usb` | 6.2 |
| FLAC | `opendac_board::flac` | 6.1 |
| Tools | `player::tools` | 4.4 |
| Remaining instructions | Other drivers, runtime and ungrouped code | 26.2 |

### Refresh the snapshot

Use a [verified distribution build](../build-map.md#local-build-output). Check the commit, dirty flag, verification status and ELF checksum in `target/dist/manifest.json`. With Rust's `llvm-tools-preview` component installed, run from the repository root.

```sh
elf=target/dist/firmware/opendac-player.elf
bin="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin"
"$bin/llvm-size" -A "$elf"
"$bin/llvm-nm" -CS --size-sort --radix=d "$elf" |
  awk '$3 ~ /^[Tt]$/ { split($4,a,"::"); k = ($4 ~ /^pvmp3/ ? "pvmp3" : a[1] "::" a[2]); bytes[k] += $2 }
       END { for (k in bytes) print bytes[k], k }' | sort -rn | head -30
```

Subtract the end address of the last section below `.high_page` from its start address to get the gap. For this build, that gives `50851840 - (50846052 + 16) = 5772` bytes.

For v0.5.7, use the [linked comparison](../verification/metrics.md) and
[measured changes](../development/057-memory.md). The [IRQ ownership
map](../development/057-lifetimes.md) distinguishes linker reservations
from live DMA and cache storage.
