# Separately linked Core B decoder

A fixed-address Core B build runs FLAC and MP3 in the linked Nano simulator.
Core A sheds **36,716 bytes** before the proof page. The complete **39,380-byte**
Core B payload still has to arrive at boot. Packing it into the current
single-load player consumes **2,664 bytes more** than the pinned image and
leaves **1,380 bytes above the 4 KiB reserve**. The strongest result is
**185,900 fewer bytes staged in HIGHRAM1**. A separate transport for the
payload exposes the Core A savings in the [simulated handoff](#separate-module-handoff-in-the-simulator).
That experiment starts with the module already in RAM at the Loader handoff.

## Linked measurements

The baseline is `6a82decb7cd45a95ad181ff3732c9d7fd4b18ac0` with Rust 1.96.0,
Clang and llvm-ar 22.1.2, the [pinned player recipe](opt-mp3.md), and LLD
`--emit-relocs`. Its extracted RX compared byte for byte with the pinned
Mac RX and had SHA-256
`45597a3ae11f3e97d89888879d71cd507f0fd02815e4c4e5d50107c2e0eb1c99`.
All source and linker edits were made in an archived scratch tree.

| Linked measurement | Pinned player | Split, payload packed |
| --- | ---: | ---: |
| Core A link text | 198,246 B | 170,918 B |
| Core A link read-only data | 17,852 B | 8,464 B |
| Core A extent through exception index, including vectors and alignment | 217,140 B | 180,424 B |
| Separate payload in the load image | 0 B | 39,380 B |
| Gap before proof at `0x03087000` | 8,140 B | 5,476 B |
| Gap above the 4 KiB reserve | 4,044 B | 1,380 B |
| Bytes staged to HIGHRAM1 | 225,280 B | 39,380 B |
| Bytes from staging end to HIGHRAM1 end | 4,096 B | 189,996 B |
| Core A load segment, including proof and padding | 229,376 B | 229,376 B |

The first CAL-only link used the existing shared panic dispatch and
occupied 41,644 bytes. Although the processor-ID check normally takes
the CAL fault branch, LLD retained Core A's crash capture and its
dependencies. Branching directly to the CAL fault shim in the Core B
panic handler recovered 2,264 bytes. The resulting payload consists of
29,854 bytes of text, two alignment bytes, 9,508 bytes of read-only data
and 16 bytes of exception index. It occupies
`0x01028000..0x010319d4` at runtime and
`0x0307c0c8..0x03085a9c` in the existing single load segment.
The Core A text and read-only data deltas include link-time
optimization, outlining and the change to Core A's own crash dispatch.

## References across the boundary

The isolated link has no undefined symbols or allocated mutable statics.
It retains 369 `R_ARM_THM_CALL`, 64 `R_ARM_THM_JUMP24` and
72 `R_ARM_ABS32` records. The decoded immediate branch targets stay in CAL
text. Reading the linked words at the absolute relocations yields 22
Thumb function addresses inside CAL text and 50 addresses inside CAL
read-only data. The baseline contains absolute pointers to low RX,
including the MP3 service checkpoint, Huffman functions, CRC bit reader
and MDCT function. Selectively copying those baseline bytes would leave
the pointers aimed at the old image.

The reset shim's register branch consumes the worker address Core A
writes into the boot vector data. The other register call and tail-call
sites are in the MP3 kernels and service, with targets selected via the
checkpoint pointer, Huffman dispatch, CRC dispatch and transform helpers.
The checkpoint is created by the CAL side and passed into C++ with its
context. It is resolved to CAL text in the isolated link. The payload is
linked for its execution address, so the copy needs no runtime relocation.

Relocation records only cover references the linker resolves. The worker
also uses hardcoded shared mailbox, context and codec workspace addresses,
the CAL zero alias for the fault latch, and MMIO for CPU ID and SysTick.
The packed image still relies on Core A to initialize the shared state
and publish it before release. The experiment uses the identical
`Context`, `Codec` and mailbox types with the same compiler and feature set.
Separate delivery would need a versioned, layout-checked shared ABI and
paired images. The relocation and disassembly checks do not prove every
possible runtime address.

## Repeat the experiment

Use a private Git archive of the baseline and point
`CXX_thumbv7m_none_eabi` and `AR_thumbv7m_none_eabi` at the already
installed pinned tools. Set `RUSTUP_TOOLCHAIN=1.96.0`,
`OPENDAC_PIN_PLAYER=1` and `CARGO_NET_OFFLINE=true`. Build via
`./scripts/player.sh build` and add `-C link-arg=--emit-relocs` next to
the ICF option in [the scratch build recipe](../../xtask/src/player.rs)
for each variant.

1. Save the baseline ELF. In the CAL build, export `worker_entry` with
   `#[unsafe(no_mangle)]` in
   [the CAL worker](../../board/src/decode_core/hardware.rs).
   Replace the scratch linker script with `ENTRY(worker_entry)` and
   `EXTERN(opendac_decode_core_reset opendac_decode_core_fault)`.
   Place `.text .text.*`, `.rodata .rodata.*` and `.ARM.exidx*` in
   their respective output sections in that order from
   `LAYOUT_CAL_RX_BASE`. Keep section GC enabled. Assert empty
   `.data` and `.bss`, a word-aligned payload end and a fit below
   `LAYOUT_HIGHRAM1_END`. To measure the initial shared-panic build,
   supply `__crash_base = LAYOUT_CRASH_BASE` and
   `__crash_stack_top = __crash_base + LAYOUT_PAGE`. Then switch the
   [panic handler](../../board/src/bin/player/crash.rs) to a direct
   `b opendac_decode_core_fault` and relink.
2. Extract the second CAL ELF with `llvm-objcopy -O binary`. Use
   `llvm-objdump -h -r -d` and `llvm-nm -u` to inspect section boundaries,
   relocations, register branches and undefined symbols. For an
   `R_ARM_ABS32` at address `P`, read the little-endian 32-bit value at
   payload offset `P - 0x01028000` and check the linked destination.
3. Restore the scratch [player linker script](../../board/player.ld)
   for Core A. Append the word-aligned `.cal_payload` output section
   after `.ARM.exidx`, with the bytes supplied by a kept `.incbin`
   input section. Point `__cal_rx_source` and `__cal_rx_limit` at this
   packed range and remove the old page-delta assertion. Keep the staged
   base, copy, readback and vector publication. Export source aliases for
   reset, fault, fault park and worker as payload base plus CAL symbol
   offset with the Thumb bit set. Change the worker address in Core A's
   stage function to use the source alias and rename Core A's unused
   local CAL shims to avoid collisions. Remove CAL dispatch from Core A's
   crash entry. The stage function's address translation now maps the
   source aliases to the fixed linked CAL addresses.
4. Compare the packed section with the extracted CAL binary and inspect
   the combined ELF with `llvm-objdump -h -p -t`. Check the proof address,
   segment size, payload range and translated entry addresses. Keep
   both ELFs private.

## Offline results and remaining limits

The packed payload matched the extracted CAL binary byte for byte.
Seven existing linked simulator tests passed, covering 44.1 kHz MP3 and
CRC fixtures, FLAC at 44.1, 48, 88.2 and 96 kHz, malformed-frame
retirement, an undefined instruction at CAL reset, and a reset that
never acknowledges. The startup-fault test used the exported packed
reset alias to patch the staged instruction. The CAL panic replay also
passed after pointing the scratch test at the isolated ELF's `panic_fmt`
and translating the packed fault-park alias. The replay checked that
Core A retired CAL, muted audio and preserved its own crash record.

```sh
NANO_RX="$split_elf" cargo test --offline --locked --release -p opendac-sim \
  --test dual_core -- --ignored linked_core_b_ linked_direct_flac \
  linked_direct_mp3 linked_irq_high_rate_flac_96k_and_88k2_match_reference
```

The existing [memory verifier](../../xtask/src/memory.rs) rejects the
split image with `invalid CAL RX mirror source`. It requires the source
to start at the RX base and end at the proof page. A production design
would need explicit load and run bounds, a manifest for the CAL payload
and entry points, and checks against stale or mismatched payloads.
Any separate storage or Loader path must supply the payload before CAL
launch without relaxing the proof page or Loader guard. The remaining
HIGHRAM1 span is unqualified for other uses. Changing its ownership or
the probe location requires warm-reset, SRAM alias, timing and physical
playback qualification. This experiment used no physical device.

## Separate module handoff in the simulator

Virtual Nano loads the Core A ELF and places the existing **39,380-byte**
`cal.bin` at `0x03024000..0x0302d9d4` before the first Reset instruction.
This injects the module at the boundary where the
[saved Loader replay](../cleanup-loader.md) stops. Core A's Reset shim
copies it to `0x03044000..0x0304d9d4` before entering Rust and before the
mount catalog can claim the original range. The copy overwrites part of
the retired Loader's modeled address range. During playback startup,
Core A's existing staging and readback copy from `0x03044000` to
`0x01028000..0x010319d4` and publish the translated CAL entry points.

| Linked measurement | Separate module |
| --- | ---: |
| Core A link text | 170,946 B |
| Core A link read-only data | 8,464 B |
| Core A extent through exception index, ending at `0x0307c0e4` | 180,452 B |
| Gap before proof at `0x03087000` | 44,828 B |
| Gap above the 4 KiB reserve | 40,732 B |
| Core A load segment, including proof and padding | 229,376 B |
| CAL module delivered separately | 39,380 B |

Removing the packed section recovers **39,352 bytes** before the proof
page compared with the packed split. The low RX extent grows by 28 bytes
after adding the Reset copy and changing vector validation to use the
staging range. The player still loads one 224 KiB segment and the new
gap is zero padding. The layout test checks the load and run addresses,
the module digest and the proof page, and searches the whole ELF for the
original module bytes. It finds neither a `.cal_payload` section nor the
complete module.

The playback test fills the staging range with dirty data before Reset,
then checks the relocated bytes before mounting a card. It overwrites the
entire Loader copy before mounting and checks that the catalog writes to
that region. MP3 at 44.1 kHz and FLAC at 48 kHz each play to EOF, restart
and stop before EOF, then restart and play to EOF again. The test checks
the complete plays against the pinned PCM references and clears CAL's
execution range between runs to require restaging. A separate FLAC run
with no preload retires silently with zero source frames credited.

The tested player is saved locally as `target/cap-core/final.elf`. Its
file SHA-256 is `2fdecb1b23f36d274c4f2c6575e2d68ca863b4b6be37fb7e0c6d52890d4cd887`
and its RX SHA-256 is `6af919212b38cecf402305c73cb71ae5fcc3249d09a4d840c00266b4491fdcfd`.
The CAL module SHA-256 is
`01f97b11535125e3eb405ab09cadfd7ea13986eb9ba900e639c1432ef4865336`.

The [scratch patch](cap-core-separate-module.patch) includes the Core A
split, the Reset copy and the dedicated simulator tests. Apply it to a
fresh archive of the pinned baseline. Use the existing private
`target/cap-core/cal.bin` or recreate it with steps 1 and 2 above. Point
the compiler variables at the locally installed Clang and llvm-ar 22.1.2.

```sh
# Run from the cap/core worktree root. Choose a fresh scratch path.
scratch="$PWD/target/cap-core/repro"
cal="$PWD/target/cap-core/cal.bin"
llvm="$PWD/target/toolchains/LLVM-22.1.2-macOS-ARM64/bin"
mkdir "$scratch"
git archive 6a82decb7cd45a95ad181ff3732c9d7fd4b18ac0 | tar -xf - -C "$scratch"
git apply --directory=target/cap-core/repro docs/development/cap-core-separate-module.patch
cd "$scratch"
export RUSTUP_TOOLCHAIN=1.96.0 OPENDAC_PIN_PLAYER=1 CARGO_NET_OFFLINE=true
export CXX_thumbv7m_none_eabi="$llvm/clang++" AR_thumbv7m_none_eabi="$llvm/llvm-ar"
./scripts/player.sh build
export NANO_RX="$PWD/target/player/thumbv7m-none-eabi/release/player"
export NANO_CAL_MODULE="$cal"
cargo test --offline --locked --release -p opendac-sim --test dual_core \
  -- --ignored linked_separate_cal_module --nocapture
```

The offline result starts at handoff. Separate Loader delivery and 48 KiB
retention are separate experiments. Physical boot and playback remain
unqualified.

## Guarded staging experiment

Apply [the guard patch](cap-core-guard.patch) after the separate-module
patch, before building in the scratch tree, and repeat the same tests.
Before releasing Core B, Core A checks the words at the final execution
address against a fixed checksum of this decoder build. The check includes
the retained-mirror path. This detects accidental damage and provides no
authentication. A production build would generate the expected value and
entry points from the companion ELF and verify the pair during packaging.

Both [saved Loader replays](cap-loader.md#actual-split-decoder-replay)
accepted the guarded pair and all four simulator tests passed. Missing
code and single-bit changes to bytes 0, 19,690 and 39,379 retired with
zero source frames, muted output and idle Core B and SD. The valid pair
passed the same MP3 and FLAC reference and restart cases. The added check
cost 80 bytes. Core A used 180,532 bytes below the proof with 44,748 bytes
free, leaving **40,652 bytes** after the 4,096-byte reserve. This recovers
36,608 bytes versus the pinned unified build. Guarded RX SHA-256
`97e669c72cdab134aee7950bede24abd716f0000ef21cc3500819a75a8bfc3f0`.
