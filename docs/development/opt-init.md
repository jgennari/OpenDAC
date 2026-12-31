# Player initialization size

The v0.7.0 audit attributed two sparse copies to `Slot::ensure_media`.
Disassembly of the macOS baseline at `e428426` traced the 1,188-byte
template to `CatalogScan::EMPTY`, copied into both the foreground scan and
the linker-owned mount walk. The 1,328-byte template initialized the mount's
`DirectoryWork`. The compiler already lowered `Compact::EMPTY` to a memory
clear and scalar stores in this build.

Both scan destinations now use a shared field-wise initializer driven by
the same typed values as `CatalogScan::EMPTY`. The mount initializes its
directory work with `DirectoryOwner::Idle` and `None`. These writes use raw
field pointers before forming references to the initialized values. Rust
chooses field offsets and enum representations.

## Linked macOS result

Built with Rust 1.96.0 and Apple Clang 21.0.0 on arm64 macOS.

| Measurement | Baseline | Candidate | Change |
| --- | ---: | ---: | ---: |
| `.text` | 198,846 B | 198,990 B | +144 B |
| `.rodata` | 20,624 B | 18,108 B | −2,516 B |
| Low RX free | 4,768 B | 7,140 B | +2,372 B |

The candidate passes the 4,096-byte low RX reserve. The baseline copy
sources at `0x030834e8` and `0x03082ee4` contain three and one nonzero bytes,
respectively. Both full byte sequences are absent from candidate `.rodata`,
and the associated large copies are gone from `Slot::ensure_media`.
The scan initializer's largest compiler-generated stack temporary is
216 bytes for directory positions. The linked IRQ pause, Back and
same-boot restart replay measured 112 B MSP and 6,576 B PSP on both ELFs.

## Verification

Build and preserve each ELF before rebuilding. Use the Rust toolchain's
`llvm-size -A` for section sizes and `llvm-objdump -d --demangle` for the
initializer disassembly.

```sh
./scripts/player.sh build
elf=$(./scripts/player.sh path)
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf"
cargo test --offline --locked -p opendac-board --features player \
    --lib --test library_player --test fat_cache
cargo check --offline --locked -p opendac-board
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
    --test nano_endurance --test dual_core -- --ignored --nocapture \
    browse_full_catalog_during_playback linked_irq_pause_back_and_same_boot_restart
```

The targeted board tests passed, including cached catalog recovery and
cursor preemption. Both linked simulator replays passed. The catalog replay
verified first mount, browsing during playback and replacement-card remount.
