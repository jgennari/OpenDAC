# Echo Nano board code

The board crate supplies the Cortex-M3 startup, display and input drivers, storage, decoder and audio paths. There are two supported firmware builds.

- [Virtual Nano player](../docs/releases.md#reproduce-packaging-locally) uses `live-player`.
- [Physical bench player](../docs/native-player-build.md) uses `audio-engine-output-irq`.

From the repository root, use `cargo test --locked -p echolab-board` for the board's host suite. The [GitHub checks](../.github/workflows/check.yml) run the linked firmware in an offline Cortex-M3 model with Python 3.12, pyelftools 0.32 and Unicorn 2.1.4. The former `offline` and `card` Thumb binaries were synthetic proofs for the renderer, stack, FAT and WAV path. The active builds test shared models on the host and exercise the linked player playback paths separately.

## Evidence and scope

- [FiiO's specifications](https://www.fiio.com/ECHONANO_parameters) identify RK NanoD. The [Rockchip TRM, Fig. 1-1](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=16) documents the two cores. Rust lists Cortex-M3 under [thumbv7m-none-eabi](https://doc.rust-lang.org/rustc/platform-support/thumbv7m-none-eabi.html).
- [TRM table 12-1, p. 261](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=261) lists SYSRAM0 (320 KiB), SYSRAM1 (256 KiB), HIGHRAM0/1 (128/256 KiB) and PMUSRAM (64 KiB). [memory](src/lib.rs) records their separate half-open ranges. The manual describes 32 KiB clock-gated blocks. Silicon capacity says nothing about availability at handoff.
- [TRM §19.3](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321) supplies three GPIO bases and data, direction and external input offsets in [registers.rs](src/registers.rs). The decoder accepts captured input bits only. Output readback descriptions differ in §§19.3.4 and 19.4.1. No pin assignment or electrical behavior is inferred.
- The [offline comparison of Nano 1.6.0 and 3.0.0](../docs/standalone.md#direct-comparison-of-nano-releases) records module 0 at `0x03050000` and first word `0x03004000` in both releases. Interpreting those words as a vector prefix is a hypothesis. The ELF uses its own reset address.

## Earlier startup and playback proofs

The retired `offline` fixture compared a Cortex-M3 store with a host checksum over 48 samples of the shared 1 kHz oscillator and one monochrome Home frame. The retired `card` fixture compared the menu-to-audio path with a fragmented WAV on a sparse simulated SD card. It checked playback, pause, end padding and removal during refill.

In the measured compact `card` run, the image used 24,056 bytes of RX, 11,028 bytes of fixed workspace and at least 3,360 bytes of the 4 KiB stack. The host and Thumb result word was `0x00059c12` with Rust 1.96.0. These synthetic checks supported the later player work. Their layout and measurements apply to the fixture.
