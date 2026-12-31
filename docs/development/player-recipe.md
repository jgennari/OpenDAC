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

`build` links the unified 224 KiB Cortex-M3 IRQ player under `target/player/thumbv7m-none-eabi/release/player`. The Thumb recipe uses size optimization (`z`) for both Rust packages. The board library switch from level 2 freed 1,536 bytes before the proof page on the v0.5.2 baseline with rustc 1.96.0. The recipe uses one Rust code generation unit with LTO. Since v0.5.5 Clang disables loop unrolling across the Thumb MP3 decoder to leave space for the USB DAC screen. Since v0.5.15 the [firmware MP3 decoder](0515-decoder-size.md) uses Clang LTO and requires a bitcode-aware archiver such as llvm-ar. Polyphase synthesis retains O3 as a separate object. The 4 KiB minimum reserve remains in force. The exact same binary is used by the emulator (desktop and OpenDAC.io WebAssembly) and on Echo Nano HW 1.0.0.

`check` audits linked memory headroom and panic paths, checks the ELF against the verifier, retains the RX image in `target/firmware/`, runs board host tests, and executes linked simulator replays. It requires `flac` for the sustained replay and refreshes the desktop simulator after success unless `OPENDAC_REFRESH_SIM=0`.

`bench-check` runs the offline memory and panic checks, linked replays, and private offline Loader replay when local fixtures are present. Add `--bench-gain` to `build`, `check` or `bench-check` to compile or verify the opt-in unloaded scope gain-sweep build. See [bench deployment](../deploy.md#optional-offline-hardware-qualification) for the local replay prerequisites. These checks cover linked layout, candidate identity and modeled behavior. Physical playback and analog measurements require separate qualification.

Use `./scripts/player.sh path` to print the linked ELF location. `CARGO_TARGET_DIR` overrides the recipe's output directory, relative to the repository root if given as a relative path. Standalone simulator tests default to the standard player ELF and accept an explicit image through `NANO_RX`. Pass `--elf` to `opendac-xtask package-player` to package from a custom directory.

## Split decoder

Use Rust 1.96.0 and the same prerequisites as the unified build.

```sh
./scripts/with-mp3-toolchain.sh ./scripts/player.sh build --split
./scripts/player.sh path --split
./scripts/player.sh check --split
```

The recipe links [Core B](split-board.md) first and reads its RX bytes,
Thumb entry offsets and ABI symbols directly from that ELF. It generates
a linker script named by the payload digest. The second link binds those
bytes to Core A in a nonallocated section. The recipe checks both ELFs
for a common ABI version, context and codec sizes and alignments. Always
build both from the same checkout and toolchain. The layout checks alone
cannot establish compatibility across Rust versions.

Open the printed ELF in [Virtual Nano](split-sim.md). Keep its sibling
`cal.elf` for the panic audit. The simulator preloads the decoder before
Reset. A raw RX export loses the decoder, so this variant skips the raw
firmware picker cache and automatic desktop refresh. The distribution
and public web player continue to use the unified build.

With the [private reference files](split-slot.md), run
`./scripts/player.sh bench-check --split` to package under
`target/player/package-split/` and replay the exact candidate with both
saved Loaders. This command performs no device I/O. Keep the package
private. The [hardware probe](cap-hardware.md) tested a fixed function
on USB power. The [split hardware run](../verification/split-nano.md) reached both codec frame counts. OLED standby blocked normal shutdown. Cold boot and early failure recovery remain open.

## Player memory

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
