# Firmware RX size and limits

The current build map assigns 192 KiB to the hardware IRQ player and 152 KiB to Virtual Nano. Earlier size probes and their recipes are kept as historical evidence. [Active builds](build-map.md)

The [muted trial](#64-kib-hardware-trial) verified the `menu64` handoff and a separate 16 KiB scratch region on HW 1.0.0. The integrated player uses a larger opt-in profile. The earlier profiles retain their existing budgets.

## Integrated player

`live-player` builds the FLAC and MP3 player with the USB menu for Live Control, USB DAC and USB File. Its package profile is `menu152-player`. It loads one 155,648-byte RX segment at `0x03050000` and runs the boot proof from its final page at `0x03075000`. The segment ends at `0x03076000`, inside the recorded stock module 0 code span. The 4 KiB stack grows down from `0x03004000`, and the ELF has no writable loaded sections. [Stock memory map](driver-layout.md)

FLAC and MP3 share the existing codec arena, PCM ring and FAT link cache. USB reserves the first 2 KiB of the codec arena at `0x03010000` while it owns the audio or file-transfer path. The firmware releases local playback and SD ownership before handing off to USB.

Run `./scripts/live-size.sh --player` to build under `target/live-player-verify` and replay WAV, FLAC, MP3 and USB modes on the Thumb ELF. The MP3 build uses a C++ cross-compiler. On macOS the default build uses `clang++` and the `llvm-ar` from Rust's `llvm-tools` component or from `PATH`. The check uses local pinned loader fixtures when available. To pack and verify a local candidate without a device, use the board Python environment.

```sh
elf=target/live-player-verify/thumbv7m-none-eabi/release/menu
candidate=target/menu152-player.candidate
target/board-venv/bin/python -B board/image/nano.py pack "$elf" \
    --profile menu152-player -o "$candidate"
target/board-venv/bin/python -B board/image/nano.py verify "$candidate" "$elf" \
    --profile menu152-player
```

## What limits RX size?

**152 KiB is the largest whole-4-KiB RX window that fits within the recorded stock module 0 code span.** HW 1.0.0 has booted the 152 KiB player and an isolated 192 KiB standalone IRQ build. The 192 KiB default uses the separately audited SYSRAM1 and CAL reservations below. The maximum usable size on the device remains unmeasured. [Physical trial](native-trials.md) · [Isolated RX192 IRQ spike](#isolated-rx192-irq-spike) · [Stock memory map](driver-layout.md)

| Limit | Evidence |
| --- | --- |
| Flash slot | 11 MiB (`0xb00000`). This is storage for the slot container. [Slot format](image.md) |
| SYSRAM1 address span | 256 KiB at `[0x03050000, 0x03090000)`, eight separately gated 32 KiB blocks. This is the raw contiguous address capacity at the current load base. SYSRAM0 below it contains the application's stack and other workspaces. PMUSRAM above it is a separate bank and power domain. [RKNanoD TRM, Table 12-1](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=261) |
| Stock M0 bound | 157,412 B at `[0x03050000, 0x030766e4)`. The 152 KiB profile ends at `0x03076000`, leaving 1,764 B inside M0. A 156 KiB window would cross that boundary. The last 4 KiB of the profile are reserved for the high-page proof, leaving 148 KiB for low RX including vectors and read-only data. [Stock memory map](driver-layout.md) · [Linker](../board/hello.ld) |
| Expanded standalone bound | `menu192-native` reaches `0x03080000` (exclusive) and leaves the top 64 KiB of SYSRAM1 for Loader margin. Its RX extends 39,196 bytes beyond stock module 0 into stock overlay destinations, including M11. Use the standalone single-module slot layout. [Build selection](../board/build.rs) · [Memory verifier](../scripts/verify-player-memory.py) · [Stock memory map](driver-layout.md) |
| CAL RX mirror | Native builds copy the whole low RX span up to the proof page at a fixed offset into `[0x01030000, 0x01060000)`, a 192 KiB reservation within the 256 KiB HIGHRAM1 bank. A 192 KiB image mirrors 188 KiB through `0x0105f000`, leaving 4 KiB. A 196 KiB image would mirror 192 KiB and fail the linker's strict end-before-boundary assertion. The CAL vectors, stack, mailbox and writable workspace are separately reserved at `[0x01000000, 0x0100d400)` in HIGHRAM0. [Linker](../board/hello.ld) · [CAL startup](../board/src/decode_core/hardware.rs) |

The pinned NandBoot2 module descriptor stores code size as a little-endian 32-bit byte count, separate from the module count and destination. Both saved copies replay the same loader implementation. Its raw and relocated vector tables both give a Loader SP of `0x03090000`. The app receives SP `0x03004000` only at handoff. In the instrumented 192 KiB linked replay, the Loader's high SP reached `0x0308f9b0` (1,616 B below its start), and Loader instructions also read a word at `0x030880d0`. Filling all of SYSRAM1 would overlap both. The replay stubs storage, cleanup and logging, so the measured footprint covers only the modeled load path. [Slot descriptor](../board/image/nano.py) · [Loader replay](loader-compat.md)

### Extended offline evidence

An in-memory extension of the [size probe](../board/image/size_spike.py) used a valid synthetic vector table and deterministic nonzero filler. Each row passed on both pinned inputs. The probe rebuilt both slot headers and the startup descriptor in memory, then checked every loaded byte, VTOR `0x03050000`, SP `0x03004000` and the branch to Reset at `0x03050400`.

| Synthetic RX | Exclusive end | Sectors read, including metadata |
| --- | --- | ---: |
| 160 KiB (163,840 B) | `0x03078000` | 323 |
| 176 KiB (180,224 B) | `0x0307c000` | 355 |
| 184 KiB (188,416 B) | `0x0307e000` | 371 |
| 192 KiB (196,608 B) | `0x03080000` | 387 |

The historical `ECHOLAB_NATIVE_RX_KIB=192` selector linked an `audio-engine` Thumb ELF (SHA-256 `2a92c4dda0f5abc073a682aff580b5a105423a0bb26728fd781c9c6038127cb2`). The memory verifier checked the single RX segment, proof page at `0x0307f000`, CAL mirror bounds and disjoint runtime reservations. Both offline Loader replays read 387 sectors and stopped at Reset.

The following historical command requires the source revision with the old selector and `audio-engine` recipe. For current builds use the [hardware IRQ recipe](native-player-build.md). The Loader checks package the ELF in memory.

```sh
export CARGO_TARGET_DIR="$PWD/target/v02/ceiling-build"
CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true \
ECHOLAB_NATIVE_RX_KIB=192 \
RUSTFLAGS='-Cllvm-args=-inline-threshold=15 -Cllvm-args=-unroll-threshold=20 -Cllvm-args=-enable-machine-outliner=always' \
    cargo rustc --offline --locked --release -p echolab-board --bin menu \
    --features audio-engine --target thumbv7m-none-eabi \
    --config 'profile.release.package.echolab.opt-level="z"' \
    --config 'profile.release.package.echolab-board.opt-level=3' \
    -- -C opt-level=z -C link-arg=--icf=safe
elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
py=target/board-venv/bin/python
"$py" -B scripts/verify-player-memory.py "$elf" --profile menu192-native
for raw in target/ref/NANO_*.img.raw; do
    "$py" -B board/image/loader_check.py "$raw" "$elf" --profile menu192-native
done
```

### Isolated RX192 IRQ spike

The archived spike from commit `2f2b3ab` linked `audio-engine-output-irq` with one 196,608-byte RX segment and a proof page at `0x0307f000`. Low RX ended at `0x03074e88`, leaving 41,336 bytes before the proof page. That margin is a measurement of the archived ELF. The linker, static RAM audit and candidate-to-ELF verification passed. Each pinned Loader replay transferred the full segment and reached Reset after reading 387 sectors. Offline tests passed digital-only startup, codec IRQ playback and same-boot restart.

On the identified HW 1.0.0 bench Nano, installation from the saved RX152 IRQ player yielded a full primary readback matching the RX192 candidate and an unchanged stock secondary. Live returned Player Home, DAC ID `43 13 10`, idle digital-only status and RX192 proof `8db6112e / 2d164975 / b6a03dc5`. A separate no-write Live → USB Loader → Live round trip returned the same proof. The spike result covers a responsive application and USB-powered return to Live. See [physical qualification](deploy.md#rx192-physical-qualification) for outstanding checks.

The local archive is `target/v024/size-spike/current-192/` with source, `result`, `memory.log`, `loader.log`, `irq-restart.log`, `install.log` and `loader-roundtrip.log`. The saved slot pair, receipt and health are in `target/deploy/slots-lugc2aqg/`. The archived ELF SHA-256 is `51740116e3efeb72df346509fd0ee553a6682972c87a351c8a752823df20039c`. The candidate and full primary readback SHA-256 is `70509c8b8240b5fabc8047f2fac55a346cf06fb6ed94f1efd040026b9185246f`.

### v0.2.5 local build comparison

The linked hardware build reproduced the spike's load segment and full candidate byte for byte. The Virtual Nano build reproduced the v0.2.4 UI size-fix Virtual load segment. Both linked memory audits passed. Both saved Loader fixtures reached Reset with each build, transferring 196,608 bytes in 387 sector reads for hardware and 155,648 bytes in 307 for Virtual Nano. The rebuilt ELF has its own digest. Keep the original ELF digest and receipt bytes when verifying the saved deployment chain. The local comparisons are recorded in `target/v025/firmware/pt-load.log`, with build and Loader logs alongside it.

## Original 32 KiB budget

The [linker](../board/hello.ld) and [packer](../board/image/nano.py) retain the 32 KiB ceiling for the original Live profile. The [slot](image.md) is 11 MiB. Slot capacity and RAM available at boot are separate limits. The current feature uses a dedicated bench screen and a shared font. The old fixed-tone command remains in the separate tone diagnostic.

| Offline Cortex-M3 measurement | RX bytes | Writable storage |
| --- | ---: | --- |
| Live bench with local controls and silent preview | 30,056 | 4 KiB stack window, no data or BSS |
| [Card, FAT, library and WAV player](player-size.md) above its harness | 16,028 | 10,516 bytes BSS plus locals |
| [USB PCM queue](../board/research/dac_size.rs) above its harness | 1,448 | 1,544 bytes for eight packets and indices |
| Planning sum | 47,532 | 12,060 bytes of buffers and library state before stack and scratch |

The Live segment contains 1,024 vector bytes, 26,054 text bytes, 2,960 read-only data bytes, 16 unwind bytes and 2 alignment bytes. That left 2,712 bytes. The sum of separate builds leaves only 1,620 bytes in 48 KiB or 18,004 in 64 KiB. Shared code may shrink a combined link. Missing drivers, clock control, error handling, UI and USB interfaces will add code. Measure that link before choosing a release budget. No compressed decoders are included.

The production linker rejects writable statics. The proposed buffer sum alone would leave only 228 bytes in the synthetic 12 KiB below the current stack. The [player probe](player-size.md#ram) also needs sector scratch space. Allocate and explicitly initialize a verified RAM region outside the stack. Use one PCM output owner across the lab, player and USB modes. Reuse mutually exclusive buffers only after TX has drained and ownership has returned. The separate 128-frame handoff (historical source: `../board/src/stream/dma.rs`) costs 2,048 bytes for two blocks if added alongside the player buffers.

## Loader evidence

Both local packages contain the [same pinned NandBoot2](loader-compat.md). The [in-memory probe](../board/image/size_spike.py) kept the menu vectors and extended its single module with deterministic nonzero test data. It compared every loaded byte and checked VTOR, SP and the branch to Reset. All eight lengths passed in each replay.

| RX bytes | Sectors read including metadata |
| --- | --- |
| 30,056 / 32,768 / 32,770 | 62 / 67 / 68 |
| 49,152 / 65,536 / 98,304 | 99 / 131 / 195 |
| 131,072 / 157,412 | 259 / 311 |

The 64 KiB range is `[0x03050000, 0x03060000)`, entirely inside the [stock module 0 code span](driver-layout.md). The replay stops at the application entry point and stubs storage. It cannot establish installed loader identity, hardware RAM ownership, crash recovery or execution at high addresses. See the [extended offline results](#extended-offline-evidence) for larger in-memory loads.

## USB DAC scope

The [stock descriptor evidence](hybrid-usb.md) suggests a first target of 48 kHz, two signed 16-bit channels, 192 bytes per millisecond. The probe links a ring that accepts exactly that packet size and expands samples to quarter-scale 32-bit slots. Host tests cover wrapping, stereo order, malformed lengths, full queues and silence on empty. The 30-byte baseline and 1,478-byte queue link include their own entry code. The queue lives in automatic storage for measurement only.

The probe omits enumeration, alternate settings, isochronous endpoints, clock drift, feedback and electrical output. The [current controller](../board/src/bin/menu/usb.rs) reserves 128 RX words and two 64-word IN regions when dynamic sizing is available. One nominal OUT payload takes 48 words before bookkeeping. Verify service time under simultaneous Live traffic, including missed packets and clock mismatch. One USB stack must own Live HID and USB audio.

## 64 KiB hardware trial

The new images deliberately span 65,536 bytes. The [linker](../board/hello.ld) places a 4 KiB test page at `0x0305f000`. The lower segment contains the application and its vectors. The intervening padding can hold new code. On the bench build the lower segment ends at `0x030576f4` after 30,452 bytes, leaving **30,988 bytes free** with the test page retained.

On startup the [firmware](../board/src/bin/menu/size.rs) checks the entire last page before branching to `0x0305fff8`. That Thumb function reverses the checksum bytes and XORs the result with the entry address. The application writes a different word at each of 4,096 positions in `[0x03004000, 0x03008000)`, reads them back, folds the values into a checksum and clears the region. The stack grows down from `0x03004000`. No buffer is shared with the active audio path during this test.

| Live report field | Expected value | Meaning |
| --- | --- | --- |
| checksum | `0x8db6112e` | FNV-1a of the final page, including the instructions |
| code | `0x2d144975` | Return value from the high function |
| ram | `0x1d843dc5` | FNV multiply and XOR recurrence over the read-back words |

The read-only `--live-size` command sends opcode `0x0c` with zero payload. Reply `0x8c` has the standard four-byte header, ASCII `RX64`, the three little-endian u32 values in table order, and zero padding. It reports the saved boot results. A failed page check skips the branch and RAM test. A failed proof blocks the bench backend. The low-memory Live and Loader paths remain available in the simulated damaged-page test.

**Offline checks.** Both complete ELFs passed the two pinned loader replays, 131 sectors each. These are two copies of one loader implementation. The MCU test observed the high entry exactly once, checked RAM clearing, exercised USB reset, wheel input, the mirror and Loader, then corrupted the last byte and verified no high call. The muted run touched 2,524 of 4,096 stack bytes. The bench playback regression touched 3,448 bytes. These are observed watermarks.

**Nano digital, HW 1.0.0, December 17, 2026.** The muted primary readback SHA-256 was `c4e5ed0086aade35e5f68dc3111a2add085db0c6c1047c6975c100d992021606`. The full secondary matched the [original stock digest](recovery.md#bench-observation-on-the-owners-unit) before and after. Live reported all three expected values, DAC ID `43 13 10`, startup checksum `29c66f8a` and PRE/ON/RUN/END all zero. Local evidence is under `target/deploy/slots-6ntf4me7/`.

**Bench restored on 64 KiB.** The muted trial acknowledged software Loader and re-enumerated on the same port. The first attempt to open Live for the second install had stopped before the Loader request because HID was busy. After it became available, the host rechecked the trial proof and verified the exact bench candidate before installing. Full primary readback matched `4ffd8f9e1f1f5b770331753c9c5b3c49dc433435bcb5e51ec4b91bee747485a7`. The stock secondary remained byte-identical. The final image returned all three proof values and the expected DAC ID. Live mirrored 1 kHz → 1.1 kHz → 1 kHz with checksums `994e8564`, `7253a8ac` and `994e8564`. Status stayed Idle at run 0, zero frames, faults, cleanup and underruns. The OLED health bit remained clear. Readbacks and logs are in `target/deploy/slots-k595_uw7/`. Neither flash test armed analog playback.

## Next experiment

The [muted buffer test](stream.md#nano-digital-measurements) now uses the first 2 KiB for two stereo blocks. The speed-optimized test leaves 3,832 bytes before the high page. Check DMA visibility, ownership, rearm deadlines, physical Stop latency and simultaneous panel traffic. Boot-time CPU access establishes neither DMA reachability nor sustained performance. A battery cold start and independent recovery after an early application crash remain separate tests.

## Reproduce offline

The historical scripts built the muted trial and local controls without a Nano and replayed local Factory Loader fixtures. See [saved diagnostic deployment](diagnostic-deploy.md) for the historical monitor workflow.

The original size estimates below use the 32 KiB bench as the baseline.

Use the board Python environment, Rust Thumb target and LLVM tools. Only the loader replay needs a private loader sample.

```sh
./scripts/live-rx-verify.sh --menu
elf=target/live-menu-verify/thumbv7m-none-eabi/release/menu
for raw in target/ref/NANO_*.img.raw; do
    target/board-venv/bin/python -B board/image/size_spike.py "$raw" "$elf"
done
./scripts/player-size.sh
./scripts/dac-size.sh
```
