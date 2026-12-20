# Virtual Nano

Virtual Nano runs the executable bytes from a local OpenDAC firmware build. The same Rust interpreter is compiled into the native emulator and its WebAssembly build. Each start creates a fresh CPU, RAM and peripheral state. Switching firmware does not flash a Nano.

| Mode | Where the code runs | What the display shows |
| --- | --- | --- |
| Emulator | Thumb instructions interpreted on the host | Frames written by the selected firmware to the modeled OLED |
| OpenDAC Live | The physical Nano | A USB mirror of the device |

## Selecting a build

Use a trusted local OpenDAC menu build. The loader accepts the linked ARM ELF (including the extensionless Cargo binary named `menu`), raw RX segment (`.bin`) or an OpenDAC single-module slot (`.candidate`). The container and vectors are checked structurally. This does not authenticate the publisher. After successful verification, `scripts/live-size.sh --menu`, `--flac` and `--player` save each distinct RX payload in `target/firmware/`. The filename identifies the build profile and the first 16 hexadecimal digits of the payload’s SHA-256. Rebuilding identical code reuses the existing file. These local files are ignored by Git. Copy any you need to keep before cleaning Cargo output.

Build and verify the Virtual Nano `live-player` (`menu152-player`, 155,648 RX bytes) with `ECHOLAB_REFRESH_SIM=0 ./scripts/live-size.sh --player`. The native `menu192-native` build is for physical bench work. [Build map](build-map.md)

From the project root, start the desktop emulator with the linked Virtual Nano output.

```sh
cargo run --locked --release -p echolab-sim -- \
    --firmware target/live-player-verify/thumbv7m-none-eabi/release/menu
```

On desktop, drag a firmware file into the window. You can also pass multiple paths after `--firmware`. The last valid file starts first. **F5** opens the file picker and **F6** cycles through imported versions. On Mac keyboards you may need to hold Fn. Drop an audio folder or add `--sd PATH` to the launch command.

The [browser emulator](../sim/web/README.md) boots the release after checking its checksum. Expand **Firmware & virtual SD** to import other builds. Choose a version and click **Run**. Use **Restart** for a fresh boot. Files stay in the tab until reload.

Mounting a virtual SD card restarts the guest. The emulator builds a read-only FAT32 volume from the selected WAV, FLAC and MP3 files. The firmware reads sectors and decodes the audio. Press Play to enable host output. The host plays the guest’s stereo I²S samples at reduced gain and mutes on focus loss. No physical DAC or SD card is needed.

## What runs

The [loader](../sim/src/nano/image.rs) extracts the RX payload mapped at `0x03050000`. The first two words give the initial stack pointer and Thumb reset address. The [CPU](../sim/src/nano/cpu.rs) fetches instructions from the guest address space. The [board](../sim/src/nano/bus.rs) handles memory accesses, including the timer, wheel, buttons, display, SD controller and audio registers. The host panel displays the resulting 512 OLED bytes. Firmware input goes through virtual pins, so the selected build controls debouncing, labels and navigation.

The model targets OpenDAC menu builds for the Echo Nano. It starts at Reset and skips the ROM loader and flash installation. The CPU implements the Thumb and Thumb-2 instructions used in the tested builds. Asynchronous interrupts and a USB host are not modeled. Firmware that needs unsupported instructions or peripherals may stop or wait. USB host enumeration, electrical behavior and real-time deadlines still need dedicated replays or hardware. Guest execution is budgeted in small slices. Slow hosts can run below real time.

## Offline regression

After building the integrated player, run the following without a device. The test compares the boot display with the independent Live reference and drives the virtual controls.

```sh
cargo test --release --locked -p echolab-sim --test nano -- --ignored
# With the browser build, Playwright cache and all three menu ELFs available
./scripts/nano-smoke.sh
```
