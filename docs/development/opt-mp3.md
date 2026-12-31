# Pinned MP3 cross-compilation

Linux player CI and local macOS builds can use upstream Clang and llvm-ar
22.1.2 for the Cortex-M3 MP3 decoder. Rust 1.96.0 embeds LLVM 22.1.2, so the C++
bitcode producer and the Rust linker use the same upstream LLVM release.
The wrapper verifies each platform archive against a checked-in SHA-256
before extracting the compiler, archiver and builtin headers. CI caches the
extracted tools under a key derived from the wrapper.
[LLVM 22.1.2 release](https://github.com/llvm/llvm-project/releases/tag/llvmorg-22.1.2)

## Build and compare

From the repository root on Apple silicon macOS 14 or later or x86-64 Ubuntu
24.04, install `curl`, `xz` and `shasum` if missing. The first run downloads
about 1.5 GB on macOS or 1.9 GB on Linux. The tools are reused from
`target/toolchains/`. For an offline first build, place the corresponding
upstream `LLVM-22.1.2-*.tar.xz` in that directory before running the wrapper.

```sh
export RUSTUP_TOOLCHAIN=1.96.0
rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal \
  --target thumbv7m-none-eabi --component llvm-tools-preview
cargo fetch --locked --target thumbv7m-none-eabi --target host-tuple
./scripts/with-mp3-toolchain.sh ./scripts/player.sh build
elf=$(./scripts/player.sh path)
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf" --profile player
cargo run --offline --locked --quiet -p opendac-xtask -- player-size "$elf" \
  --report target/mp3-player-size.json
```

Use the same Git revision, Rust toolchain, Cargo lockfile and build profile
on both hosts. Clear any `RUSTFLAGS`, `CXXFLAGS` and `ARFLAGS` overrides,
including target-specific variants, before comparing. Compare the
`rx_sha256` values in the two JSON reports. `player-size --snapshot` prints
the ELF SHA-256, RX SHA-256, low RX free bytes, text bytes and read-only data
bytes on its first line. Use the RX hash for firmware byte comparisons.

For the native fallback, run `./scripts/player.sh build` directly. It uses
`clang++` on `PATH` and the Rust toolchain's `llvm-ar` or `llvm-ar` on `PATH`.
You can also set `CXX_thumbv7m_none_eabi` and `AR_thumbv7m_none_eabi` to
compatible binaries. Host and simulator decoder builds use their native
C++ tools.

## Results

The v0.7.0 audit localized the 652 B Linux-to-macOS text difference mostly
to MP3 code generation. The audit's two native builds differed in Clang
version, so they serve as baselines for the pinned comparison.

| Player at base `e428426` | .text | .rodata | Low RX free |
| --- | ---: | ---: | ---: |
| v0.7.0 Linux release audit | 199,498 B | 20,624 B | 4,116 B |
| macOS Apple Clang 21.0.0 | 198,846 B | 20,624 B | 4,768 B |
| macOS upstream Clang 22.1.2 | 198,814 B | 20,624 B | 4,800 B |

Pinned macOS builds in two separate Cargo target directories produced
byte-identical ELFs and an RX SHA-256 of
`6de19ead2a15665c74676416c4fa314e6a4433ad16a057fc3da6feeeb4c71969`.
Switching back to the native compiler in the same target directory reproduced
the baseline RX SHA-256
`84a2ad348abd8b2d1ddcb7fb57140a414d093d1ae21b7a17b120cbd3eedbd6b1`.
The pinned build gained 32 B over the native macOS baseline and passed
`verify-memory` with 704 B above the 4,096 B reserve. The decoder keeps its
size-optimized C++ LTO and separate `-O3` polyphase synthesis object.
This isolated experiment did not compare a pinned Linux build with the
macOS hash above.

The six host decoder tests and eleven linked MP3 simulator tests passed.
The linked cases cover PCM, CRC fixture checksums, sample rates, exact EOF
and gapless transitions. These results cover offline layout and simulated
playback. Physical decoder timing and underruns still require bench
qualification.

```sh
OPENDAC_TEST_MP3_FFMPEG=ffmpeg cargo test --offline --locked -p opendac-board \
  --features player --test mp3_decode
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test dual_core -- --ignored linked_direct_mp3 linked_mp3_rate_ linked_gapless_auto_advance_at_48k
```

## Integrated player reproducibility

The earlier baseline hashes above predate Rust metadata normalization.
With the integrated size changes, pinning Clang alone produced equal
section sizes but different function ordering. Cargo's host-specific
crate metadata affected the Rust symbol names. The pinned player recipe
uses [a Rust compiler wrapper](../../scripts/player-rustc.sh) to set
a common disambiguator for the three Thumb workspace crates only.
Cargo still controls cache filenames. The pinned recipe takes over
`RUSTC_WORKSPACE_WRAPPER` for the firmware compile. Host build scripts,
the simulator and ordinary native builds keep their own settings.

Run `node --test scripts/player-rustc.test.mjs` to check argument handling.
Compare the raw image hashes with the procedure above. ELF files can still
differ in non-loaded symbol and string tables. When upgrading Cargo, check
the metadata argument form and repeat the two-host comparison.
