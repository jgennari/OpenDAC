# Phase 5 player budget

The offline release candidate is signed little-endian stereo PCM16 WAV at
48 kHz. WAV carries 192,000 PCM bytes per second and needs no heap decoder.
The separate [Nano FLAC candidate](../firmware/board-library.md#native-flac-firmware) uses a 96 KiB execution window and 71 KiB of additional RAM. The [integrated player](../firmware/firmware-size.md#integrated-player) shares that workspace with [MP3](../firmware/board-mp3.md) and [USB modes](../firmware/usb-modes.md) and uses a 152 KiB execution window. The Nano player model below compiles for
Cortex-M3, but its current metadata-enabled state exceeds the observed
scratch window even before accounting for the rest of the firmware.

## Linked live-player memory qualification

Build the standalone `menu152-player` ELF and check it with the Rust
`echolab-xtask` memory checker. The build below uses the current
[`live-size.sh`](../../scripts/live-size.sh) player build, which writes under
`target/live-player-verify`.

```sh
CARGO_TARGET_DIR=target/live-player-verify ECHOLAB_REFRESH_SIM=0 \
  ./scripts/live-size.sh --player-build
elf=target/live-player-verify/thumbv7m-none-eabi/release/menu
cargo run --offline --locked --quiet -p echolab-xtask -- verify-memory "$elf" --profile menu152-player
PLAYER_MEMORY_TEST_ELF="$elf" cargo test --offline --locked -p echolab-xtask memory
```

The [checker](../../xtask/src/memory.rs) reads the unstripped ELF.
It verifies the Cortex-M3 loader contract, disjoint allocated sections,
stack and Reset vectors, linker symbols for runtime RAM, and the final-page
Thumb entry and checksum used by the boot proof. A failed check exits
nonzero. The report identifies the input ELF by SHA-256 and gives half-open
address ranges. Runtime RAM sizes come from the
[linker](../../board/hello.ld) and the
[player](../../board/src/bin/menu/media.rs), since those buffers are
initialized by the firmware outside the loaded image.

| Region | Range in the checked ELF | Margin or use |
| --- | --- | --- |
| Below-stack guard | `[0x03002000, 0x03003000)` | Unmapped in offline replay |
| Descending stack | `[0x03003000, 0x03004000)` | 4,096 bytes. Scratch starts at the initial SP |
| Scratch | `[0x03004000, 0x03008000)` | 32,768 bytes to the codec arena |
| Media and PCM state | Scratch prefix below `0x03006000` | At least 32 bytes between objects by the compile-time assertion |
| WAV PCM ring | `[0x03006000, 0x03008000)` | 8,192 bytes |
| FLAC/MP3 frame workspace | `[0x03010000, 0x03019400)` | 37,888 bytes |
| Compressed PCM ring | `[0x03019400, 0x03021400)` | 32,768 bytes |
| FAT link cache | `[0x03021400, 0x03021c00)` | 2,048 bytes. The codec partitions fill the arena |
| Codec page tail | `[0x03021c00, 0x03022000)` | 1,024 bytes of replay page rounding, then 4,040 bytes to recorded stock M33/M60 data |
| Low RX | `[0x03050000, 0x03074cb8)` | 840 bytes to the high page for this link |
| High proof page | `[0x03075000, 0x03076000)` | Fills the last 4,096 bytes of RX. The full segment ends 1,764 bytes before the recorded stock M0 code end |

The boot proof writes and clears all of scratch before Media and the WAV
ring take ownership. The linker places the diagnostic PCM pool in the scratch
prefix. The live-player path leaves that pool inactive. FLAC and MP3 use the
same workspace, ring and FAT cache for one selected track at a time. USB
DAC and File each use `[0x03010000, 0x03010800)` after local playback and
SD close. These checks validate the bounds of the intended overlays.
The standalone candidate overwrites stock M0 code and uses part of the
recorded stock data range for scratch. The guard ranges describe the
checker and replay layout. Physical protection of those ranges requires
separate evidence. [Stock memory map](../hardware/driver-layout.md)

Offline Cortex-M3 replays of the same ELF exercised WAV, FLAC, MP3, USB DAC
and USB File. Observed stack use was 3,432 bytes for WAV, 3,600 for the
short FLAC fixture and 3,600 for MP3, leaving 664, 496 and 496 bytes
respectively. The [direct FLAC output build](../firmware/player-stop.md#flac-reserve-follow-up) reached 3,600 stack bytes
at 1,100, 2,100 and 2,700 µs modeled CMD17 data delay with 44.1 kHz FLAC.
These are workload-specific
watermarks. Live confirmed the high page and scratch on the first
152 KiB hardware boot. Remaining hardware checks include battery cold boot,
exclusive SRAM ownership and physical aliasing, stack high-water during
real playback and USB transitions, and sustained SD, USB and I²S service
under device timing.

## Cortex-M3 memory and library capacity (5C)

These are compiler layouts from the [historical Thumb link probe](https://github.com/jgennari/OpenDAC/blob/6115dc2a2f8d97db8aa4e430ebb67b31b5df0479/board/examples/phase5_budget.rs)
with Rust 1.96.0. The probe reports object sizes through ELF symbols. It does
not measure stack high-water marks or a complete linked standalone image.

| Object | Bytes | Scope |
| --- | ---: | --- |
| `Player` | 11,616 | Browser, catalog, active-list snapshot, playback cursor and gain |
| `Index<32, 2048>` | 3,016 | Included in `Player`. 32 slots, 2,048 text bytes |
| `InfoReader` | 720 | Included in `Player` through the in-flight tag scan |
| `WaveInfo` | 524 | Included in `InfoReader` |
| `DirectoryCursor` | 1,320 | One shared cursor retains long-name working state |
| `Entry` / `FileCursor` | 120 / 32 | Retained source entries and detached file positions |
| `Fat32<'_, ()>` | 568 | Volume and one cached 512-byte sector, excludes the device |
| `Ui` / `Framebuffer` | 160 / 512 | One normal UI and one framebuffer, bench feature adds state |
| Two 128-frame stereo slot blocks | 2,048 | Existing objective 4 PCM pool |
| One 128-frame PCM16 staging block | 512 | Output for the refill callback, before 32-bit slot expansion |

The modeled player, FAT volume, UI, one display buffer and the 128-frame
pipeline total **15,416 bytes**, leaving **968 bytes** in the observed
16 KiB scratch window. A separate 512-byte SD staging sector would leave
456 bytes for further scratch allocations. The model excludes the SD host
state, a second framebuffer, Live and the separate 4 KiB stack. The Thumb
probe asserts at least 512 bytes of headroom in this model.
The WAV reader uses a 512-byte automatic decode buffer.
Keep that scratch and nested call frames in the stack budget. Phase 4 measured
3,292 of 4,096 stack bytes in a separate muted workload, leaving 804 bytes
in that run. The 64 KiB bench trial reached 3,448 bytes. Re-measure with
Music, including mount, path changes, refills, Live and OLED. [Phase 4 stream
measurements](../firmware/stream.md#phase-4-buffered-qualification) · [64 KiB firmware proof](../firmware/firmware-size.md#64-kib-hardware-trial)

The earlier per-depth cursor model used 27,064 bytes. Consolidating that
cursor stack reduced `Player` to 17,664 bytes. The current model shares one
directory cursor between Folders and catalog, reconstructs traversal from
parent ordinals, keeps one reusable file cursor per indexed track, and
derives folder identity from retained aliases. Replaying directory entries
after an ownership switch trades extra reads for lower RAM. Each background
poll still permits at most one physical sector read. The folder page and
playing-list snapshot retain their labels and remain available during
playback. The older modeled `i2s::Buffers` uses 9,600 bytes for 480-frame
blocks. The budget above uses the two 128-frame objective 4 blocks.

The board's current offline limits are **32 indexed tracks, 2,048 bytes of
interned UTF-8, eight entries per visible folder page and eight nested
levels**. Each distinct text value consumes its byte length plus two.
For example, 32 unique 40-byte titles, eight 24-byte album names, four
24-byte artists and four distinct 24-byte album artists consume 1,760 bytes.
Long or unshared names can exhaust the arena with fewer than 32 tracks.
These are software bounds. Physical capacity needs an integrated RAM and
stack measurement. The Folders browser uses its own paging and still works
after a full metadata catalog. [Metadata limits](../firmware/music-index.md)

### Repeat visits and repeat boots

Keep the catalog in RAM while the same volume remains mounted. Its browse
orders are already built, so revisits avoid directory and tag reads for
indexed tracks. Removal or remount drops both cached metadata and its path
resolvers. Current background work suspends during a playing or paused
session, so scan time can extend past the next Stop.

Defer a persistent index until cold Nano scans and validated cache restores
can be timed on the same media. A full 32-slot cache must recover locators as
well as tags, so it needs more than the 2,048-byte text arena on disk. A
serialized cache could store compact locators, track numbers and string
records, and regenerate browse orders while loading. Keep cache storage
outside the read-only card. An on-device store would need its own qualified
space and write lifecycle. A host-built sidecar on a read-only-mounted card
could help as a separate experiment, with the same validation costs and
failure behavior.

Version the encoding and bind the cache to the volume, directory entries
and tag content it describes. A volume ID or FAT modification timestamp
alone cannot detect replacement or in-place edits in all cases. Validate
record lengths, bounds, checksums, UTF-8, order references and locators
before publication. A checksum detects damaged cache bytes. Freshness
requires checking the card. Full validation can repeat enough directory or
tag I/O to erase a small library's benefit. On any mismatch, discard the
candidate and let Folders and the cold scan proceed. Compare first usable
page and first playable selection separately from full index completion,
since the cold path is already designed to offer Folders before indexing.
No repeat-boot gain is established from host decoder timing.

## Offline codec comparison (5D)

Generated 30-second, 48 kHz stereo fixtures contain either modulated tones
with low-level seeded noise or higher-amplitude seeded noise. Encoders were
FFmpeg 9.0.2 PCM16, FLAC level 5 and libmp3lame 192 kb/s CBR. Decoders were
the simulator's locked Symphonia 0.6.1 components, built individually with
the same streaming benchmark on an Apple M1 Max, and the board's WAV reader
built for the same host. Every decode produced 1,440,000 stereo frames.

| Host decoder | Fixture | Encoded bytes | Decode median | Realtime multiple | Peak requested heap |
| --- | --- | ---: | ---: | ---: | ---: |
| Board WAV reader | Mix | 5,760,150 | 0.311 ms | 96,566× | No decoder heap |
| Board WAV reader | Noise | 5,760,152 | 0.477 ms | 62,910× | No decoder heap |
| Symphonia WAV | Mix | 5,760,150 | 3.681 ms | 8,149× | 85,128 B |
| Symphonia WAV | Noise | 5,760,152 | 3.643 ms | 8,235× | 85,128 B |
| Symphonia FLAC | Mix | 3,655,345 | 19.142 ms | 1,567× | 151,588 B |
| Symphonia FLAC | Noise | 5,863,152 | 21.346 ms | 1,405× | 170,278 B |
| Symphonia MP3 | Mix | 721,322 | 24.747 ms | 1,212× | 109,324 B |
| Symphonia MP3 | Noise | 721,324 | 25.192 ms | 1,191× | 109,326 B |

The medians are seven in-memory runs including format/decoder setup and
interleaved PCM output per packet. Source file reads happen before timing.
The harness reuses a packet-sized output buffer and discards decoded PCM.
Its Rust allocator meter reports peak requested bytes above the preloaded
fixture baseline, including transient buffers, with no stack, allocator
overhead or OS RSS accounting. The simulator ordinarily keeps a complete
decoded WAV and has a separate output-size cap. Neither desktop measurement
includes the Nano's storage, gain ramp, OLED or scheduler.

| Isolated host executable | Mach-O `__text` | Mach-O `__TEXT` |
| --- | ---: | ---: |
| Symphonia WAV/PCM | 373,768 B | 491,520 B |
| Symphonia FLAC | 453,352 B | 606,208 B |
| Symphonia MP3 with ID3v2 | 552,972 B | 737,280 B |

These executables include their benchmark, common decoder infrastructure
and Rust runtime code. Relative to the WAV executable, FLAC added 79,584
text bytes and MP3 added 179,204 text bytes at this host link. The numbers
cannot be added to firmware or converted to a Thumb size. Symphonia relies
on `std` and allocation in the existing workspace. Its default 64 KiB
reader buffer already exceeds the 16 KiB verified scratch space, even
before parsing or output state.

Symphonia exposed title, artist, album, album artist, disc and track from
FLAC Vorbis comments and MP3 ID3v2.3 on both fixtures. The WAV benchmark
uses the shared bounded INFO parser for board metadata. It exposed title,
artist, album and track from these FFmpeg WAV files. FFmpeg's WAV fixtures
did not carry album artist or disc in the recognized INFO fields.
The shared metadata tests exercise all six fields as well as malformed,
oversized and missing tags. [Metadata limits](../firmware/music-index.md)

### Nano decision

One 128-frame block lasts 2.667 ms. The historic 2.265–2.343 ms Phase 4
refill maxima leave 324–402 µs against that nominal period. At 48 MHz this
is about 15,552–19,296 cycles, roughly 122–151 cycles per frame, as an
illustration of remaining margin under those specific runs. It is not
available CPU time established for an SD workload. FLAC reduced this mix
to 121.8 kB/s, but noise reached 195.4 kB/s, above WAV. MP3's CBR reduced
both to 24.0 kB/s and was lossy. The measured FLAC packets yielded up to
4,096 frames (85.33 ms and 16,384 bytes of PCM16), and the MP3 packets up
to 1,152 frames (24 ms and 4,608 bytes). Whole-packet decoding and
whole-packet output staging would consume a significant share of the
memory and service budgets. Host realtime multiples give no usable Cortex-M3
deadline. A compressed candidate needs a bounded, `no_std`-capable decoder,
small retained state, an incremental output path and a fresh Thumb link.
Measure worst service slice, startup and refill under SD, OLED and Live
load before expanding the Nano format list. [Phase 4 refill headroom](../firmware/stream.md#phase-4-buffered-qualification)

## Integration and diagnostic checks

`Ui::standalone` opens the Music browser. The default UI is still used by
the diagnostic boot paths. The model passes `Ui` and a caller-owned mounted
`Fat32` to `Player`. The scheduler handles input and `Service::Flush` or
`Service::Remount` first, polls the selected WAV header with `poll_start`,
and supplies a PCM16 slice with `refill`. Queue only returned frames, retire
the final block before calling `finish`, and discard staged or queued
output after a flush or device error. Run `poll_background` when the
foreground allows it. Keep the source and cursor scoped to that mount.

The existing [legacy link probe](player-size.md) re-linked in this snapshot.
Its full WAV stage with the older `Library` and modeled 480-frame buffers
used a 19,436-byte RX span and 10,516 bytes of BSS. The older report recorded
16,068 bytes of RX and the same BSS. The probe's FAT stage grew from 5,628
to 8,108 bytes. Substituting the menu's 1 KiB vector table yields 20,452
bytes, 4,068 over legacy 16 KiB. These sizes do not include the current
`Player` service or a physical output driver.

The existing Thumb menus linked under their own ceilings with size
optimization and LTO. The default Live image occupied 21,388 bytes.
Legacy menu and probe occupied 15,154 and 12,512 bytes. Live Bench occupied
31,046 bytes, leaving 1,722 in its 32 KiB window. Live Bench64's low segment
occupied 31,368 bytes, leaving 30,072 before the separate 4 KiB proof page.
The menu linker still rejects writable statics. These are build checks of the
diagnostic entry points. Live sustain also linked at 30,538 bytes. The
diagnostic menu uses its existing boot path. The offline workspace suite
passed, with the Nano round-trip test ignored by its hardware gate. The
seven board player integration tests also passed after the cursor
compaction, including index capacity, folder paging, modeled PCM delivery
and recovery. Runtime emulator verification of diagnostic control paths
required the retired Python Unicorn emulator, which is no longer part of the
build.

## Historical fixture generation

**Removed in v0.3.0.** The Python fixture generator that made the Phase 5 budget WAV/FLAC/MP3 files is no longer in the tree. The size tables and measurements above remain as historical evidence. The [historical benchmark source](https://github.com/jgennari/OpenDAC/blob/6115dc2a2f8d97db8aa4e430ebb67b31b5df0479/board/examples/phase5_budget.rs) retains the standalone Symphonia comparison. The [current board WAV benchmark](../cleanup-research.md#host-checks) takes a local fixture. See the [build map](../build-map.md) for active firmware artifacts.
