# EchoLab v0.0.1 · first boot experiment

**First USB-powered hardware boot confirmed on 2026-12-16.** The goal is one recognizable screen from a standalone Rust program. No storage, audio, charging, controls, USB or shutdown service runs in this build. A player running it could become unresponsive.

![Simulated diagnostic screen](hello.png)

## First hardware result

On HW 1.0.0 with stock SW 1.6.0, the owner confirmed “EchoLab / Hello Joey” after two USB Loader resets with USB still connected. The first reset returned to Loader. The second left Loader and the screen appeared. Build `8064723` used the corrected one-module layout, 6,784 RX bytes and GPIO0 software I²C. EchoLab did not drive GPIO2. This demonstrates a visible frame under those conditions. [Loader reentry and stock restoration](recovery.md#recovery-after-hello) succeeded. Battery-only Hello startup and panel timing remain unverified.

Both original slots matched the backup before installation. Full 11 MiB readbacks before reboot gave these SHA-256 values.

| Slot | Contents | Digest |
| --- | --- | --- |
| Primary | EchoLab | `b62998b6781de96948a2876b11245c464d1f7796a2c711ea035b42f1d74dbac4` |
| Secondary | Original, untouched | `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45` |

## Reproduce on the host

Install the Rust target and use the [board Python environment](../board/README.md) with Unicorn and pyelftools. From the repository root run

```sh
rustup target add thumbv7m-none-eabi
PYTHON=target/board-venv/bin/python ./scripts/hello.sh
target/board-venv/bin/python -B -m unittest discover -s board/image -v
```

For the desktop preview use `cargo run --locked -p echolab-sim -- --snapshot target/hello.png hello`. The preview shares the Rust pixel renderer. It does not contact USB.

To check the bench backups before building, pass the directory containing both original slot files as the single argument to `scripts/hello.sh`. Each file must match the fingerprint recorded in [the recovery log](recovery.md). For a separate comparison run `python3 -B board/recovery/factory.py "$BACKUP_DIR" --retail "$IMG"` with the extracted FiiO 1.6.0 image. Neither backup is required to generate the candidate.

## What the checks establish

1. The native reference encodes the greeting into four pages. The simulator test compares its 128 × 32 screen with the shared Rust framebuffer.
2. The [startup experiment](startup.md) uses a [verifier](../board/hello/verify.py) executes the Thumb instructions, observes GPIO changes and decodes the serial traffic. With acknowledgement it checks the configuration and all 512 pixel bytes. When the address is rejected the code releases the lines and enters its fault loop.
3. The [slot tool](image.md) and [its implementation](../board/image/nano.py) packages only the linked application in an experimental 11 MiB layout. The script reopens the file, checks its structure and compares its executable bytes with the ELF. The same build reuses a matching local candidate. The candidate contains no factory payload and stays in the ignored target directory.

## Replay the reference loader

For an optional offline check with a local [factory package](https://github.com/BlackVllad/ECHO-Firmware-Tool/tree/main/Firmware), set `HELLO_FACTORY` to the path of either [pinned package](loader-compat.md). The 1.5 file is labeled NANO but filed under Echo Mini. The two packages have identical 33,941-byte BOOT sections starting at offset 102. The [reference check](../board/hello/reference.py) verifies the entire file digest and reads the stage in memory using the [Rockchip BOOT format](https://github.com/Rockbox/rockbox/blob/master/utils/rknanoutils/rkboottool/rkboottool.c). It replays the on-disk candidate through the application load routine. No package or loader bytes go into the candidate.

```sh
HELLO_FACTORY="/path/to/factory.img" PYTHON=target/board-venv/bin/python ./scripts/hello.sh
```

The old candidate could load every byte and still fetch invalid vectors. **Discard builds from before the vector destination fix.** The corrected one-module layout reaches Reset in the reference loader. See the [replay results and limitations](loader-compat.md). The earlier standalone verifier begins at Reset and checks the subsequent application behavior independently.

## What still needs evidence

The installed loader identity, actual memory and clock state, and behavior after a stalled application remain unknown. The reference loader entry at `0x0304a8ce` selects GPIO2.6 as an output and drives it high. Replaying through `0x0304a8e8` with both low and high initial values for .4 and .15 leaves those bits unchanged. This covers only that prefix. The [installed application trace](panel-startup.md) shows further changes during display startup.

The [bus driver](panel-bus.md) assumes a powered, reset-ready panel and external pull-ups. It leaves GPIO2 untouched, including the ambiguous wheel/reset pin and potential power controls. The chosen page mapping is the stock fallback. The actual profile, timing and acknowledgement behavior remain unmeasured. Even a successful transfer could produce a blank display.

Prioritize a passive boot trace of the display bus and power state, then compare the observed transactions with the verifier. Healthy USB Loader access and verified application backups do not establish restore after a failed boot. The diagnostic has no normal exit. See the [observed recovery](recovery.md#recovery-after-hello) for the limits of this test.
