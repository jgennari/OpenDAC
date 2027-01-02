# Echo Nano memory map

The split player has 224 KiB of resident Core A RX and a 48 KiB Core A extension. Core B has a 48 KiB slot in the companion module. The chip has 1 MiB of SRAM across five banks. One KiB is 1,024 bytes.

The [physical trial](../development/rx224.md) verified startup, decoding, playback and Loader return on one unloaded HW 1.0.0 Nano. Battery cold boot and recovery from an actual early crash remain open.

## From power-on to playback

1. The chip starts in 16 KiB of factory boot ROM. The loader copies the player from persistent flash into SRAM, where Core A runs it.
2. Core A checks the companion module in SYSRAM0 and later copies the retained decoder into HIGHRAM1 for Core B. The 4 KiB startup proof stays on Core A.
3. During playback the player reads chunks of a song from microSD into a circular buffer. The decoder turns compressed audio into PCM samples. Small PCM buffers feed the audio output while the next samples are prepared.
4. Flash and microSD retain their contents when power is removed. The player rebuilds its working state in SRAM at startup.

The [bench recovery record](../recovery.md) reports 983,040 sectors, or **480 MiB visible to the loader** assuming 512-byte sectors. Two 11 MiB application slots were read back. Each slot is a container with headers and padding. The two payloads occupy about 2.8% of one slot. The remaining 458 MiB outside those slots is unaccounted for here. Raw flash capacity and free space are unconfirmed.

## Where the 1 MiB goes

| SRAM bank | Capacity | Player use |
| --- | ---: | --- |
| SYSRAM0 | 320 KiB | Core A stacks, scratch, audio and filesystem buffers |
| SYSRAM1 | 256 KiB | 224 KiB player image and 32 KiB loader margin |
| HIGHRAM0 | 128 KiB | Core B reserves 55 KiB for vectors (4), stack (8), shared messages and context (4), decoder workspace (37), and PEQ state and control (2) |
| HIGHRAM1 | 256 KiB | Core B decoder execution copy and 128 KiB Core A mount catalog |
| PMUSRAM | 64 KiB | Separate low-power bank, outside the player budget |

Bank sizes follow [RKNanoD TRM, Table 12-1](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=261). See the [layout constants](../../src/nano_layout/mod.rs), [linker script](../../board/player.ld) and [Core B reservations](../../board/src/decode_core/hardware.rs). Gaps require ownership, power and clock checks before reuse.

## Core A working memory

| SYSRAM0 start | KiB | Purpose |
| --- | ---: | --- |
| `0x03000000` | 12 | Below the player stack, ownership unconfirmed |
| `0x03003000` | 4 | Startup and interrupt stack |
| `0x03004000` | 16 | Scratch, temporary space reused after startup |
| `0x03008000` | 8 | Application stack for calls and local variables |
| `0x0300a000` | 4 | Crash record and emergency stack |
| `0x0300b000` | 20 | Explicitly reserved, [physical ownership unresolved](../development/player-recipe.md#player-memory) |
| `0x03010000` | 37 | First part of the native playback arena |
| `0x03019400` | 32 | Remaining native playback arena, including source input |
| `0x03021400` | 2 | FAT filesystem buffers |
| `0x03021c00` | 9 | Codec page tail and separation before the companion |
| `0x03024000` | 48 | CAL source and padding within the companion |
| `0x03030000` | 48 | Core A RX extension |
| `0x0303c000` | 16 | Gap above the companion, unallocated |
| `0x03040000` | 12 | One active playback renderer after the idle probe |
| `0x03043000` | 10 | Settings source data |
| `0x03045800` | 10 | Equalizer source data |
| `0x03048000` | 24 | Gap including the relocated Loader during boot |
| `0x0304e000` | 8 | Core A foreground state after handoff |

The relocated Loader uses part of the gap and foreground regions during boot.
The [v1.3 playback candidate](../development/130-playback.md#current-placement-and-recovery)
probes 32 KiB within that gap after handoff. Keep those bytes out of the
general allocation budget. The screen loader keeps this area across normal transport
changes. The image size limit is 10 KiB including the header.
The [Nano trial](../verification/v130-nano.md) exercised both renderers
during SD and internal playback. The measured growth above the 4 KiB
reserve is 8,124 B in main RX, with 5,096 B free in the extension and
832 B of foreground state available. Count each budget separately.

Core A keeps the CAL source at its load address.

Count shared space once. After the boot test clears scratch, card and media state occupy its base. The last 4 KiB accommodates listing data and a 32-byte diagnostic marker. The IRQ player puts DMA buffers in the combined 69 KiB playback arena. USB File and USB DAC share a 32 KiB overlay at its start after retirement. Core B shares its own 37 KiB decoder workspace between FLAC and MP3. See the [buffer lifetimes and handoff tests](../development/057-lifetimes.md).

The [20 KiB reservation and 185 KiB gap](../development/057-memory.md#sysram0-ownership) retained their test patterns at simulator checkpoints. That measurement predates the catalog. The gap now comprises the 9, 48, 48, 72 and 8 KiB rows above. The [saved Loader replay](../development/cap-loader.md) tested a second module in the catalog reservation before the application took ownership. The [Core B experiment](../development/057-coreb.md) shortened the copy by 5,360 bytes on the sprint baseline but failed the layout verifier. The split player copies only the decoder.

## Executable ranges

| Half-open range | KiB | Use |
| --- | ---: | --- |
| `0x03050000..0x03087000` | 220 | Core A vectors, instructions, constants, exception index and growth room |
| `0x03087000..0x03088000` | 4 | Fixed startup proof |
| `0x03088000..0x03090000` | 32 | Loader margin |
| `0x03030000..0x0303c000` | 48 | Validated Core A extension |
| `0x01028000..0x01034000` | 48 | Core B decoder budget |
| `0x01034000..0x0103f000` | 44 | Gap before the mount catalog |
| `0x0103f000..0x0105f000` | 128 | Mount catalog |
| `0x0105f000..0x01060000` | 4 | Upper guard |

The [Loader replay](firmware-size.md) observed a read at `0x030880d0`, just 208 bytes beyond the image. Its stack starts at `0x03090000`. The replay stubs storage, cleanup and logging. Keep the upper block reserved. The [linker](../../board/player.ld) also requires the mirror to stop before the bank ends.

## Historical unified image measurements

Local RX SHA-256 is `45597a3ae11f3e97d89888879d71cd507f0fd02815e4c4e5d50107c2e0eb1c99`. Toolchains can change these figures. Check the CI size report before budgeting a feature.

| Linked contents | Bytes |
| --- | ---: |
| Interrupt vectors | 1,024 |
| Instructions (`.text`) | 198,246 |
| Constants and lookup tables (`.rodata`) | 17,852 |
| ARM exception index and alignment | 18 |
| Gap before the fixed startup page | **8,140** |
| Startup proof (`.high_page`) | 4,096 |
| **Total** | **229,376** |

### Approximate feature costs

The [size report](../verification/metrics.md) assigns linked bytes by symbol. Inlining, shared functions and anonymous data affect attribution.

| Feature | Local code (B) | Constants (B) |
| --- | ---: | ---: |
| Other or unattributed | 38,506 | 8,579 |
| Library and queue | 29,270 | 0 |
| USB | 18,212 | 0 |
| SD and FAT | 15,248 | 0 |
| MP3 | 21,616 | 8,759 |
| Display and UI | 24,506 | 0 |
| Playback and codec output | 36,764 | 0 |
| Core B worker | 2,018 | 0 |
| Signal tools | 5,906 | 514 |
| FLAC | 6,200 | 0 |

### Refresh the snapshot

Run `./scripts/with-mp3-toolchain.sh ./scripts/build-dist.sh --verify` from the repository root. Match the clean commit, verification status and checksums in the [distribution manifest](../build-map.md#local-build-output) to `target/dist/firmware/player-size.json`. For GitHub, download the matching workflow's `player-elf` artifact and run the same analyzer on the extracted ELF.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- player-size /path/to/player --report ci-size.json
```

Subtract the minimum reserve from the reported low RX free bytes to budget new code. Check the packed RX hash against the released player before using a CI report as the next release baseline.
