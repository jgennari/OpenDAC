# IRQ player source hygiene

Both Cortex-M3 profiles use the same IRQ-capable player. High-rate FLAC
uses linked DMA with an IRQ, while lower-rate FLAC, WAV and MP3 can still
use direct DMA. USB DAC retains its existing PCM FIFO service. The Cargo
feature `audio-engine-output-irq` enables firmware. Use the `player`
feature alone for the host renderer.

The [device loop](../../board/src/bin/player/device.rs) handles idle UI,
media deadlines and USB personality changes.
[Playback scheduling](../../board/src/bin/player/device/playback.rs)
handles control scans and paced OLED updates during audio.
[USB Control](../../board/src/bin/player/device/usb_control.rs) serves
reports and handles reset deferral. The [media slot](../../board/src/bin/player/media.rs)
owns mount scheduling and library state. Its [storage adapter](../../board/src/bin/player/media/storage.rs)
owns SD access and SD01 reporting, while [media playback](../../board/src/bin/player/media/playback.rs)
handles admission, decode input, and teardown.

The binary denies unsafe Rust by default. Explicit expectations cover raw
MMIO, linker symbols and arena access, interrupt entry and assembly. Apply
new exceptions at the operation and document its safety conditions. Add
register bases to [registers.rs](../../board/src/registers.rs) and stack
bounds to [nano_layout](../../src/nano_layout/mod.rs), which also supplies
the linker definitions. The MSP and PSP retain their 32-byte canaries.
The 4 KiB scratch tail formerly used by the polled PCM queue stays reserved
in the memory map and retains its original verifier symbol. PCM1 retains
its zero counters on the IRQ player. Use NTV1 for local playback counters.

## Reproduce

Run from the repository root with the toolchain and offline dependencies
listed in the [build map](../build-map.md).

```sh
cargo check --offline --locked -p opendac-board --features player
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq \
  --lib --test library_player --test native_output_stop --test native_pipeline \
  --test native_source --test usb_personalities
./scripts/player.sh virtual build
OPENDAC_REFRESH_SIM=0 ./scripts/player.sh virtual check
./scripts/player.sh hardware build --elf-only
hardware_elf="$(./scripts/player.sh hardware path)"
cargo run --offline --locked -p opendac-xtask -- verify-memory "$hardware_elf" --profile hardware
NANO_RX="$hardware_elf" cargo test --offline --locked --release -p opendac-sim \
  --test audible --test dual_core -- --ignored
```

The memory check covers the 152 KiB Virtual Nano RX window and the
private 192 KiB hardware RX window, the aligned proof pages, and the 4 KiB
MSP and 8 KiB PSP reservations. The linked Nano tests check boot, tool
output, FLAC and MP3 playback, and SD01/PCM1 report compatibility. The
[rollover replay](rollover.md) checks exact I²S samples and DMA timing
against both fixtures. It uses the longer fixture to observe decoder work
during a foreground stall, since the short one can reach decoder EOF
before that stall.

These are host tests, linked memory checks and simulated digital
playback. Hardware boot, physical SD and USB timing, and analog output
require separate bench qualification. Keep the hardware ELF private.

## Verification results

With Rust 1.96.0 on macOS arm64, the host `player` feature checked
successfully and the targeted board suites passed 267 tests. Five
fixture-dependent tests remained ignored. Clippy passed for Virtual Nano
and the hardware `bench-gain` configuration with warnings denied.

Both linked ELFs passed the offline memory verifier. Low RX ended
2,092 bytes before the proof page on Virtual Nano and 38,140 bytes
before it on hardware. The hardware ELF passed all 24 linked
`audible` and `dual_core` replay tests in the simulator. Virtual Nano
passed all 50 linked checks, including the sustained FLAC test with
10,243,548 exact source frames.
