# EchoLab v0.0.1 · first boot experiment

**Offline candidate only.** The goal is one recognizable screen from a standalone Rust program. No storage, audio, charging, controls, USB or shutdown service runs in this build. A player running it could become unresponsive.

![Simulated diagnostic screen](hello.png)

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

## What still needs evidence

The verifier supplies the initial processor state. It does not run the factory loader. The [published factory-loader analysis](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/factory-loader-analysis.md) concerns a different service package. Validate whether the installed loader accepts a single-module layout, whether it supplies the assumed RAM and clocks, and what happens after a stalled application.

The [bus driver](panel-bus.md) assumes a powered, reset-ready panel and external pull-ups. It leaves GPIO2 untouched, including the ambiguous wheel/reset pin and potential power controls. The chosen page mapping is the stock fallback. The actual profile, timing and acknowledgement behavior remain unmeasured. Even a successful transfer could produce a blank display.

Prioritize a passive boot trace of the display bus and power state, then compare the observed transactions with the verifier. Healthy USB Loader access and verified application backups do not establish restore after a failed boot. Keep this file off the device.
