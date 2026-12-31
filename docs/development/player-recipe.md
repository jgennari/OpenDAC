# Offline player recipe

Run [`scripts/player.sh`](../../scripts/player.sh) from the repository root. The wrapper runs
the Rust recipe with Cargo offline and locked. Build prerequisites are the Rust
`thumbv7m-none-eabi` target and a C++ cross-compiler with a compatible archiver
for MP3. Use the [pinned MP3 toolchain](opt-mp3.md) to match the compiler and
archiver used by Linux CI.

```sh
./scripts/player.sh build
./scripts/player.sh check
./scripts/player.sh bench-check
./scripts/player.sh path
```

All four commands use the split player. `--split` is a compatibility alias. Add
`--bench-gain` to select the private split build for unloaded scope gain
sweeps. Use the same options for `build`, `path` and verification when
working with that variant.

`build` links both cores. `path` prints the Core A ELF path. `CARGO_TARGET_DIR`
overrides the recipe's output directory, relative to the repository root
when given as a relative path. `check` audits the linked layout and panic
paths, runs board host tests and executes linked simulator replays. The
sustained replay requires `flac`. Standalone simulator tests default to
the standard player ELF and accept an explicit image through `NANO_RX`.

## Split decoder

Use Rust 1.96.0. The Thumb recipe uses Rust size optimization (`z`), one
code generation unit and LTO. The [firmware MP3 decoder](0515-decoder-size.md)
uses Clang LTO and needs a bitcode-aware archiver such as `llvm-ar`.
Polyphase synthesis keeps O3 as a separate object. The 4 KiB minimum
reserve remains in force.

The recipe links [Core B](split-board.md) first and reads its RX bytes,
Thumb entry offsets and ABI symbols directly from that ELF. It generates
a linker script named by the payload digest. The second link binds those
bytes to Core A in a nonallocated section. The recipe checks both ELFs
for CAL ABI 2 and matching context and codec sizes and alignments. The final link places selected UI and library text in the Core A extension. The recipe fills a resident checksum word from the complete linked companion bytes. Always
build both from the same checkout and toolchain. The layout checks alone
cannot establish compatibility across Rust versions.

Open the ELF printed by `path` in the updated desktop emulator. Keep the
sibling `cal.elf` for Core B (CAL) symbols used by the panic audit and
replay. The simulator preloads the companion before Reset. Distribution packaging writes
the 16-byte ODP1 header, 224 KiB of resident RX and the 96 KiB companion to the
public `.bin`. The updated emulator also accepts supported historical images
with decoder payloads up to 48 KiB.
Pass `--elf` to `opendac-xtask package-player` when packaging an ELF
from a custom directory. [ELF loading](split-sim.md) · [Release packaging](../releases.md#tagged-player-and-website)

With the [private reference files](split-slot.md), run
`./scripts/player.sh bench-check` to verify the exact split candidate and
replay it with both saved Loaders. This command performs no device I/O.
Keep the package private. The [hardware probe](cap-hardware.md) tested a
fixed function on USB power. The [split hardware run](../verification/split-nano.md)
reached both codec frame counts. OLED standby blocked normal shutdown.
Cold boot and early failure recovery remain open.

## Player memory

The 8 KiB foreground arena occupies `0x0304e000..0x03050000`. Core A initializes
`DeviceMenu` in place after Reset checks the companion in its Loader delivery window.
The relocated Loader may use the foreground arena before handoff. The arena has linker bounds and a
linked Thumb usage symbol. The memory report shows bytes used and free for
the arena and remaining bytes for retained CAL. The arena adds no segment
or mutable static. The 8 KiB process stack and its guard still apply.

The linked handoff tests start with nonzero foreground memory and check
the remaining gap and unused arena tail through USB File, USB DAC, remount,
playback restart, crash recovery and CAL fault retirement. The arena-only
builds used 1,920 B of foreground state and left 6,272 B free. With Rust 1.96.0,
the pinned macOS toolchain linked 39,224 B of CAL with 1,736 B free, and Ubuntu
24.04 x86-64 with Clang 18 linked 39,920 B of CAL with 1,040 B free. Linked
USB round trips on both simulated USB buffer layouts and the IRQ
pause-and-restart metrics workload peaked at 112 B on MSP and 4,624 B on PSP.
Repeat stack and timing measurements with integrated PEQ. Physical ownership
remains open.

v0.5.4 uses one paged catalog and [three cached listings](052-cache.md). [Group paging](054-groups.md) reuses track hint storage. FLAC and [MP3](054-id3.md) share one scanner slot. Remounting clears the listings. Build with `./scripts/player.sh build` after upgrading. The old RAM observation, pattern and mount index options have been removed. The private bench gain option changes audio policy only.

The [linker](../../board/player.ld) marks the 20 KiB between the crash and codec workspaces as reserved. The memory checker requires both bounds and the current listing cache layout. Use the matching tagged checker for historical ELFs. The linked simulator seeds all 5,120 words and checks them through playback, panic, warm restart and USB handoffs. These tests do not establish physical RAM ownership.

```sh
cargo run --offline --locked -p opendac-xtask -- verify-memory "$(./scripts/player.sh path)"
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release -p opendac-sim --lib -- --ignored linked_crash linked_music_usb_file
```

## v0.5.6 firmware headroom

The first DAC error build left 3,392 bytes free on Linux CI, below the 4,096-byte reserve. On macOS with Rust 1.96.0 and Apple Clang 21, increasing LLVM's inlining threshold from 10 to 15 raised the free space from 4,580 to 4,916 bytes. The original image also reported DMA underrun during navigation. All 18 linked endurance tests passed at 15.

Storing small MP3 scale-factor counts and short-band indices as bytes raised local free space to 5,500 bytes. The largest short-band endpoint is 192. Long-band indices still need 16 bits for 576. C++ list initialization checks the ranges. The five `mp3_decode` tests passed, including PCM and FIFO checksums, as did the linked cross-folder, FLAC navigation and near-EOF shutdown regressions. Run `./scripts/build-dist.sh --verify` to retest the complete image. Compiler versions affect both size and timing.

A longer run exposed an additional timing limit. The Linux-built player reported an underrun while filling the Now Playing frame near MP3 EOF. Rectangles now update up to eight OLED pixels per byte between audio service calls. The `byte_fills_match_clipped_pixel_writes` test checks every horizontal start and width through one pixel past the right edge, both ink values and bottom clipping against individual pixel writes. The three navigation and shutdown replays also passed with this change.

## v0.5.13 firmware headroom

Internal batching and the larger File banks left 3,528 bytes before the
proof page on the local macOS build. [Packing MP3 code lengths](../../board/vendor/pvmp3/README.md)
raised this to 4,184 bytes with the existing compiler flags, memory layout
and 4,096-byte reserve. The host decoder tests passed with unchanged goldens.

### Identical RX folding

The player linker folds identical code (`--icf=all`) and permits folding
identical read-only data (`--ignore-data-address-equality`). Firmware must
use function and constant contents rather than distinct addresses as identity;
do not add function-pointer or constant-pointer identity comparisons. Writable
storage, linker reservations and the 4,096-byte reserve are unchanged. Folding
shares existing instruction sequences without adding calls or decompression.
The note-name renderer also uses two-byte names instead of twelve slices.

On the local Rust 1.96.0 macOS toolchain, these changes recover **1,244 bytes**
against the 4,456-byte baseline: low RX ends at `0x030859bc`, leaving **5,700
bytes** before the proof page. Folding alone recovers 1,088 bytes; the compact
note names recover another 156 bytes in the combined link. Linux CI must
remeasure its own image; applying the local saving to its reported 3,344-byte
baseline would leave 4,588 bytes, but that is not a Linux measurement.

Validation: `./scripts/player.sh build`, `verify-memory --profile player`,
119 UI tests (including all 88 note names), the three player recipe tests,
and linked MP3/CRC, high-rate FLAC, gapless format transitions and IRQ
pause/back/restart replays passed. Six linked panic and Music/File/DAC
handoff tests also passed. Baseline and candidate IRQ restart replays
both used 112/4,096 bytes MSP and 6,464/8,192 bytes PSP. Audio service points,
loops and compiler optimization settings are unchanged. These are linked
simulator results, not measured analog or physical deadline evidence.
