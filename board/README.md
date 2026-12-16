# Echo Nano offline startup proof

For hardware work see [Hello](../docs/hello.md) and the [silent menu](../docs/menu.md). The older `offline` binary described here remains a separate smoke test.

This experiment runs a Rust entry point in a Cortex-M3 CPU emulator. Keep the ELF on the host. There is no device I/O, updater, boot image, vendor code, allocator or peripheral initialization.

## Reproduce from the workspace root

The board crate needs stable Rust with Cargo (edition 2024), the installed `thumbv7m-none-eabi` standard library component and the workspace lockfile. The Rust target uses the bundled linker. Host checks also use rustfmt and Clippy. The ELF check needs Python 3.11+ (tested with 3.12), pyelftools 0.32 and Unicorn 2.1.4 with a native wheel for the CI host. No external binutils, QEMU or probe is required.

```sh
cargo fmt -p echolab-board -- --check
cargo clippy --locked -p echolab-board --all-targets -- -D warnings
cargo test --locked --workspace
```

CI can provision Python dependencies in a disposable environment. This example uses uv and an already installed Python 3.12. For a fully disconnected run, pre-cache the packages and Cargo dependencies and set `UV_OFFLINE=1 CARGO_NET_OFFLINE=true`.

```sh
uv venv --python 3.12 --no-python-downloads target/board-venv
uv pip install --python target/board-venv/bin/python pyelftools==0.32 unicorn==2.1.4
PYTHON=target/board-venv/bin/python ./board/check.sh
```

With the dependencies already available to `python3`, run `./board/check.sh` directly. It runs the board library tests, obtains the native reference word, builds the release ELF and verifies it. To inspect an existing build independently with uv and the pinned dependencies in [verify.py](verify.py), run

```sh
cargo build --locked --release -p echolab-board --bin offline --target thumbv7m-none-eabi
expected=$(cargo run --locked --quiet --release -p echolab-board --bin offline)
uv run --python 3.12 --no-python-downloads board/verify.py \
  target/thumbv7m-none-eabi/release/offline "$expected"
```

## From the menu to the audio buffer

The second half of `./board/check.sh` runs [card](src/bin/card.rs) on the host and under Unicorn. The same UI opens a fragmented stereo WAV on a sparse simulated [SD card](../docs/sd.md). The [FAT32 reader](../docs/fat.md) and [music browser](../docs/board-library.md) feed the [I²S model](../docs/i2s.md). The mock DMA sink checks every stereo pair across playback, pause and end padding. A second run removes the card during refill and checks that partial data is discarded. Both runs contribute to a single result word.

The playback fixture now runs with the menu's 4 KiB stack. `board/check.sh` builds the Thumb version with size optimization and link-time optimization. The following measurements use Rust 1.96.0 and the same host and Thumb result word, `0x00059c12`.

| Resource | Earlier playback fixture | Compact fixture |
|---|---:|---:|
| Executable image | 58,440 bytes | 24,056 bytes |
| Observed stack use, lower bound | 8,860 bytes | 3,360 bytes |
| Fixed workspace | 9,600 bytes | 11,028 bytes |

The workspace holds 9,600 bytes of audio buffers, a 916-byte browser and a 512-byte mock SD FIFO. The emulator fills this region with nonzero bytes before startup. The fixture reuses the workspace for the second run. The FAT reader shares a single sector between metadata and file reads.

CI rejects compact images larger than 32 KiB and reserves 512 bytes of the stack by checking the stack pointer at basic block boundaries and scanning dirty bytes after execution. These checks cover the exercised paths. They cannot establish worst-case stack use with interrupts, real peripherals or other cards. The linker allows a 64 KiB code window for profiling unoptimized layouts. **Keep this ELF off the player.** It still exceeds the 16 KiB diagnostic image budget.

Next steps include assigning real memory, validating card access and DMA timing, checking [codec mute and gain](../docs/codec.md) under load and testing [power handling](../docs/power.md). The [rocker diagnostic](../docs/adc.md) stays silent and separate.

## Evidence and scope

- [FiiO's specifications](https://www.fiio.com/ECHONANO_parameters) identify RK NanoD. The [Rockchip TRM, Fig. 1-1](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=16) documents the two cores. Rust lists Cortex-M3 under [thumbv7m-none-eabi](https://doc.rust-lang.org/rustc/platform-support/thumbv7m-none-eabi.html).
- [TRM table 12-1, p. 261](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=261) lists SYSRAM0 (320 KiB), SYSRAM1 (256 KiB), HIGHRAM0/1 (128/256 KiB) and PMUSRAM (64 KiB). [memory](src/lib.rs) records their separate half-open ranges. The manual describes 32 KiB clock-gated blocks. Silicon capacity says nothing about availability at handoff.
- [TRM §19.3](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321) supplies three GPIO bases and data, direction and external input offsets in [registers.rs](src/registers.rs). The decoder accepts captured input bits only. Output readback descriptions differ in §§19.3.4 and 19.4.1. No pin assignment or electrical behavior is inferred.
- The [offline comparison of Nano 1.6.0 and 3.0.0](../docs/standalone.md#direct-comparison-of-nano-releases) records module 0 at `0x03050000` and first word `0x03004000` in both releases. Interpreting those words as a vector prefix is a hypothesis. The ELF uses its own reset address.

## Synthetic handoff for the offline startup test

[offline.ld](offline.ld) allocates only the following windows. All ends are exclusive. None is known to be free on a player.

| Range | Purpose |
| --- | --- |
| `0x03000000..0x03000004` | One uninitialized result word in SYSRAM0 |
| `0x03003000..0x03004000` | 4 KiB descending stack in SYSRAM0 |
| `0x03050000..0x03054000` | Up to 16 KiB of read-only executable image in SYSRAM1 |

The emulator supplies the initial SP and Thumb PC from the first eight bytes. Only one core runs, with no interrupts. There is no complete exception table, address remapping, data copy or BSS clearing. The linker rejects nonempty data and BSS. Real loader reservations, core state, clocks, watchdog, vector routing, board wiring and recovery remain open. No bootability or hardware timing is established.

## What a passing check proves

The host and Thumb builds both call [startup_marker](src/lib.rs). The input to 32-bit FNV-1a is 48 little-endian signed 16-bit samples of the shared 1 kHz oscillator, then 4,096 bytes of 0 or 1, one per pixel in row-major order from the shared default home screen. The renderer uses its real 512-byte packed framebuffer. A host test fixes the blank-screen reference at `0x50b4676e` and requires the home screen to differ. The home hash can change with the UI.

The verifier uses [Arm build attributes](https://github.com/ARM-software/abi-aa/blob/main/addenda32/addenda32.rst), load segments, symbols and vector bytes to check the unstripped ELF. Unicorn then starts at the Thumb vector with the modeled SP. It maps the image RX, stack RW and one RW page for the result because mappings are page-granular. It permits only one non-stack write, a four-byte store to the result address. It checks the value against the native build, reads it back and requires execution to reach `idle` within 500,000 instructions. A panic, unexpected write, unmapped access or timeout fails the proof. The instruction budget has no timing significance.
