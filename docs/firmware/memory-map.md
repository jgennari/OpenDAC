# Echo Nano memory map

The **v0.5.7 GitHub build has 4,628 bytes free** before the fixed startup page. The player must keep 4,096 bytes free, leaving **532 bytes for growth**. The local Apple Silicon build has 1,744 bytes above the same reserve. Use the tighter build when planning features.

Both measurements use [commit e85994a](https://github.com/jgennari/OpenDAC/commit/e85994aca97eb50f23eba250152a01bd8692ca75) for Echo Nano HW 1.0.0. The clean local distribution passed verification. The [GitHub build](https://github.com/jgennari/OpenDAC/actions/runs/51371389391) uses Linux. The chip has 1 MiB of SRAM across five banks. One KiB is 1,024 bytes. Linked sizes and reservations describe the layout. Actual stack use varies by workload.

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
| `0x03010000` | 37 | First part of the native playback arena |
| `0x03019400` | 32 | Remaining native playback arena, including source input |
| `0x03021400` | 2 | FAT filesystem buffers |
| `0x03021c00` | 185 | Outside the allocations above, availability unconfirmed |

Count shared space once. After the boot test clears scratch, card and media state occupy its base. The last 4 KiB accommodates listing data and a 32-byte diagnostic marker. The IRQ player puts DMA buffers in the combined 69 KiB playback arena. USB File and USB DAC reuse its first 2 KiB after retirement. Core B shares its own 37 KiB decoder workspace between FLAC and MP3. See the [buffer lifetimes and handoff tests](../development/057-lifetimes.md).

The local pause, Back and restart replay used 112 of 4,096 bytes on the interrupt stack and 4,504 of 8,192 bytes on the application stack. The [20 KiB reservation and 185 KiB gap](../development/057-memory.md#sysram0-ownership) retained their test patterns at simulator checkpoints. Neither is available for allocation until ownership is established on hardware. The [Core B experiment](../development/057-coreb.md) shortened the copy by 5,360 bytes on the sprint baseline but failed the layout verifier. The shipping copy remains 188 KiB.

## What fits in the player image

| Linked contents in bytes | GitHub Linux | Local Apple Silicon |
| --- | ---: | ---: |
| Interrupt vectors | 1,024 | 1,024 |
| Instructions (`.text`) | 163,418 | 162,206 |
| Constants and lookup tables (`.rodata`) | 23,424 | 23,424 |
| ARM exception index and alignment | 18 | 18 |
| Gap before the fixed startup page | **4,628** | **5,840** |
| Startup proof (`.high_page`) | 4,096 | 4,096 |
| **Total** | **196,608** | **196,608** |

The GitHub build gained 336 bytes over published v0.5.6. Constants shrank by 468 bytes and instructions grew by 132. The [local sprint comparison](../development/057-memory.md#image-savings) gained 480 bytes against `c0756ae`. Expanding the fixed image would require reviewing the [loader margin](firmware-size.md) and Core B copy.

### Could the image grow?

**224 KiB is an unverified experiment.** An image of that size would end just before `0x03088000`, leaving the top 32 KiB block of SYSRAM1 untouched. The [recorded Loader replay](firmware-size.md) read a word at `0x030880d0`, only 208 bytes above that boundary. Its stack descended at least 1,616 bytes from `0x03090000`. A full 256 KiB load would overlap both. The replay stubs some operations, so these observations cannot establish the safe limit.

Core B also constrains growth. With the current [linker](../../board/player.ld), a 224 KiB image would copy 220 KiB into a 192 KiB window. Even a 196 KiB image would reach the end of that window and fail the strict boundary check. A larger player needs a smaller or relocated mirror and fresh Loader, startup and recovery checks.

### Approximate feature costs

The [size report](../verification/metrics.md) assigns linked bytes by symbol. Inlining, shared functions and anonymous data affect attribution. Both builds have identical constant totals per group. Removing a feature may save a different amount.

| Feature | GitHub code (B) | Local code (B) | Constants (B) |
| --- | ---: | ---: | ---: |
| Other or unattributed | 27,494 | 27,156 | 13,052 |
| Playback and codec output | 35,796 | 35,796 | 0 |
| MP3 | 23,162 | 22,288 | 9,858 |
| Display and UI | 21,638 | 21,638 | 0 |
| Library and queue | 19,978 | 19,978 | 0 |
| USB | 11,998 | 11,998 | 0 |
| SD and FAT | 9,438 | 9,438 | 0 |
| Signal tools | 5,822 | 5,822 | 514 |
| FLAC | 6,200 | 6,200 | 0 |
| Core B worker | 1,892 | 1,892 | 0 |

### Refresh the snapshot

Run `./scripts/build-dist.sh --verify` from the repository root. Match the clean commit, verification status and checksums in the [distribution manifest](../build-map.md#local-build-output) to `target/dist/firmware/player-size.json`. For GitHub, download the matching workflow's `player-elf` artifact and run the same analyzer on the extracted ELF.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- player-size /path/to/player --report ci-size.json
```

Subtract the minimum reserve from the reported low RX free bytes to budget new code. Check the packed RX hash against the released player before using a CI report as the next release baseline.
