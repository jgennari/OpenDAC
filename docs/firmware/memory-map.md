# Echo Nano memory map

The **224 KiB player** leaves **34,512 bytes for growth** in the measured Apple Silicon build after protecting the 4,096-byte minimum. The image and Core B mirror each use 32 KiB more SRAM. Writable capacity stays unchanged. The chip has 1 MiB of SRAM across five banks. One KiB is 1,024 bytes.

The [physical trial](../development/rx224.md) verified startup, decoding, playback and Loader return on one unloaded HW 1.0.0 Nano. Battery cold boot and recovery from an actual early crash remain open.

## From power-on to playback

1. The chip starts in 16 KiB of factory boot ROM. The loader copies the player from persistent flash into SRAM, where Core A runs it.
2. Core A copies 220 KiB of that image into a separate RAM bank for Core B, the audio decoding worker. The 4 KiB startup proof stays on Core A.
3. During playback the player reads chunks of a song from microSD into a circular buffer. The decoder turns compressed audio into PCM samples. Small PCM buffers feed the audio output while the next samples are prepared.
4. Flash and microSD retain their contents when power is removed. The player rebuilds its working state in SRAM at startup.

The [bench recovery record](../recovery.md) reports 983,040 sectors, or **480 MiB visible to the loader** assuming 512-byte sectors. Two 11 MiB application slots were read back. Each slot is a container with headers and padding. The 192 KiB player occupies about 1.7% of one slot. The remaining 458 MiB outside those slots is unaccounted for here. Raw flash capacity and free space are unconfirmed.

## Where the 1 MiB goes

| SRAM bank | Capacity | Player use |
| --- | ---: | --- |
| SYSRAM0 | 320 KiB | Core A stacks, scratch, audio and filesystem buffers |
| SYSRAM1 | 256 KiB | 224 KiB player image and 32 KiB loader margin |
| HIGHRAM0 | 128 KiB | Core B reserves 53 KiB for vectors (4), stack (8), shared messages and context (4), and decoder workspace (37) |
| HIGHRAM1 | 256 KiB | Core B's 220 KiB executable copy starts 32 KiB into the bank, leaving 4 KiB above it |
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

Count shared space once. After the boot test clears scratch, card and media state occupy its base. The last 4 KiB accommodates listing data and a 32-byte diagnostic marker. The IRQ player puts DMA buffers in the combined 69 KiB playback arena. USB File and USB DAC share an 8 KiB overlay at its start after retirement. Core B shares its own 37 KiB decoder workspace between FLAC and MP3. See the [buffer lifetimes and handoff tests](../development/057-lifetimes.md).

The [20 KiB reservation and 185 KiB gap](../development/057-memory.md#sysram0-ownership) retained their test patterns at simulator checkpoints. Neither is available for allocation until ownership is established on hardware. The [Core B experiment](../development/057-coreb.md) shortened the copy by 5,360 bytes on the sprint baseline but failed the layout verifier. The current layout moves the entire low image instead.

## Executable ranges

| Half-open range | KiB | Use |
| --- | ---: | --- |
| `0x03050000..0x03087000` | 220 | Core A vectors, instructions, constants, exception index and growth room |
| `0x03087000..0x03088000` | 4 | Fixed startup proof |
| `0x03088000..0x03090000` | 32 | Loader margin |
| `0x01028000..0x0105f000` | 220 | Core B mirror copied before release from reset |
| `0x0105f000..0x01060000` | 4 | Upper guard |

The [Loader replay](firmware-size.md) observed a read at `0x030880d0`, just 208 bytes beyond the image. Its stack starts at `0x03090000`. The replay stubs storage, cleanup and logging. Keep the upper block reserved. The [linker](../../board/player.ld) also requires the mirror to stop before the bank ends.

## What fits in the player image

Local RX SHA-256 is `e2b6a3166fff391ba85243199cf51e646011da8af22c0ee1e790590c040a986f`. Toolchains can change these figures. Check the CI size report before budgeting a feature.

| Linked contents | Bytes |
| --- | ---: |
| Interrupt vectors | 1,024 |
| Instructions (`.text`) | 162,206 |
| Constants and lookup tables (`.rodata`) | 23,424 |
| ARM exception index and alignment | 18 |
| Gap before the fixed startup page | **38,608** |
| Startup proof (`.high_page`) | 4,096 |
| **Total** | **229,376** |

### Approximate feature costs

The [size report](../verification/metrics.md) assigns linked bytes by symbol. Inlining, shared functions and anonymous data affect attribution.

| Feature | Local code (B) | Constants (B) |
| --- | ---: | ---: |
| MP3 | 22,288 | 9,858 |
| Other or unattributed | 27,156 | 13,052 |
| Playback and codec output | 35,796 | 0 |
| FLAC | 6,200 | 0 |
| Core B worker | 1,892 | 0 |
| Library and queue | 19,978 | 0 |
| SD and FAT | 9,438 | 0 |
| Display and UI | 21,638 | 0 |
| USB | 11,998 | 0 |
| Signal tools | 5,822 | 514 |

### Refresh the snapshot

Run `./scripts/build-dist.sh --verify` from the repository root. Match the clean commit, verification status and checksums in the [distribution manifest](../build-map.md#local-build-output) to `target/dist/firmware/player-size.json`. For GitHub, download the matching workflow's `player-elf` artifact and run the same analyzer on the extracted ELF.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- player-size /path/to/player --report ci-size.json
```

Subtract the minimum reserve from the reported low RX free bytes to budget new code. Check the packed RX hash against the released player before using a CI report as the next release baseline.
