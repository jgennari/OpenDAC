# Virtual Nano

Virtual Nano runs the executable bytes from a local OpenDAC firmware build. The same Rust interpreter is compiled into the native emulator and its WebAssembly build. Each start creates a fresh CPU, RAM and peripheral state. Switching firmware does not flash a Nano.

| Mode | Where the code runs | What the display shows |
| --- | --- | --- |
| Emulator | Thumb instructions interpreted on the host | Frames written by the selected firmware to the modeled OLED |
| Connected Device | The physical Nano | A USB mirror of the device |

## Selecting a build

Use a trusted local OpenDAC player build. The loader accepts the linked ARM ELF (including the extensionless Cargo binary named `player`), raw RX segment (`.bin`) or an OpenDAC single-module slot (`.candidate`). The container and vectors are checked structurally. This does not authenticate the publisher. After successful verification, `scripts/player.sh check` saves each distinct RX payload in `target/firmware/` using `opendac-xtask keep-firmware`. The filename identifies the build profile and the first 16 hexadecimal digits of the payload’s SHA-256. Rebuilding identical code reuses the existing file. These local files are ignored by Git.

Build the unified player (229,376 RX bytes) and verify the linked ELF. The exact same player binary is used by the emulator and on physical hardware. [Build map](../build-map.md)

From the project root, build, verify and open the player in the emulator.

```sh
./scripts/player.sh build
OPENDAC_REFRESH_SIM=0 ./scripts/player.sh check
cargo run --locked --release -p opendac-sim -- \
    --firmware "$(./scripts/player.sh path)"
```

On desktop, drag a firmware file into the window. You can also pass multiple paths after `--firmware`. The last valid file starts first. **F5** opens the file picker and **F6** cycles through imported versions. On Mac keyboards you may need to hold Fn. Drop an audio folder or add `--sd PATH` to the launch command.

The [browser emulator](../../sim/web/README.md) boots the release after checking its checksum. Use **Firmware** below the emulator to import other builds. Choose a version and click **Run**. Use **Restart** for a fresh boot. Files stay in the tab until reload.

Mounting a virtual SD card restarts the guest. The emulator builds a read-only FAT32 volume from the selected WAV, FLAC and MP3 files. The firmware reads sectors and decodes the audio. Press Play to enable host output. The host plays the guest’s stereo I²S samples through the modeled codec attenuation/mute state (a guest restart resets volume to 15%) and mutes on focus loss. No physical DAC or SD card is needed.

## Third-party Nano images

The website offers only OpenDAC by default. To run another firmware, choose **Firmware → Import**, select a trusted local Nano `.IMG` and click **Run**. Switch back by selecting OpenDAC and clicking **Run**. Imported files stay local and never become installer inputs. On desktop, drop the image into the emulator window. See the [build instructions](../../sim/README.md#browser).

The local RECHO 1.0.0 and nanoFi development (17b7c9b) images both showed upright menus with the wheel on the right. Use **R** to turn the virtual device if needed. These observations apply to those specific images.

RECHO 1.0.0 reached its main menu on a fresh virtual device. Mounting a WAV on the virtual SD card restarts the guest. Use the arrow keys to highlight **SD card** and Space (Play) to open it, then Space again to open a track. Enter clicks the wheel, which RECHO uses for Now Playing. Firmware settings and guest writes to virtual internal storage are discarded on restart.

The [IMG reader](../../sim/src/nano/retail.rs) checks a specific RKnanoFW descriptor layout in compact updates and 11 MiB updates with a four-byte trailer. V3 startup loads module 1, uses the interrupt-driven internal SD controller and samples the wheel with Timer 0. It bounds every segment, loads the initial program and data into RAM, and leaves overlays on the disposable [internal SD model](../development/internal-storage.md). The guest reads those bytes as needed. Virtual Nano models the guest's OLED orientation, SysTick and calculation-core mailbox interrupts, and polled DAC transactions. Unsupported controller modes, boot ROM behavior and other firmware layouts may fail. Structural checks do not authenticate a file.

Run the synthetic tests without external firmware. The optional RECHO command uses the original RECHO 1.0.0 image (SHA-256 `e25b80963c7a0654f5804021a5ff9ffb904810595731001e164e3cbec392ecfd`).

```sh
cargo test -p opendac-sim --lib retail
RECHO_IMG=/absolute/path/NANOV001.IMG cargo test --release -p opendac-sim --lib recho_navigation -- --ignored
NANOFI_IMG=/absolute/path/NANOV300.IMG cargo test --release -p opendac-sim --lib nanofi_navigation -- --ignored
```

The second test checks menu changes, SD reads and nonzero simulated I²S words from a generated 44.1 kHz stereo WAV. Host output stayed silent during this test. Audible playback, timing and other firmware versions remain [open verification work](https://github.com/jgennari/OpenDAC/issues/13). No third-party image is bundled.

## What runs

The [loader](../../sim/src/nano/image.rs) extracts the RX payload mapped at `0x03050000`. The first two words give the initial stack pointer and Thumb reset address. The [CPU](../../thumb/src/cpu.rs) fetches instructions from the guest address space. The [board](../../sim/src/nano/bus.rs) handles memory accesses, including the timer, wheel, buttons, display, paced SD controller and audio registers. A second Thumb CPU context (`CAL`/Core B) runs on the same timeline with shared SYSRAM/HIGHRAM and the staged RX mirror, per-core SysTick, CRU reset/gating and cross-core exclusive-monitor invalidation. The model includes DMAC1 channel 5 direct and linked I²S1 transfers, native-rate I²S cadence, Core A NVIC IRQ 6 and Cortex-M exception entry/return, an in-process DWC2 EP0 USB Control host, CS43131 codec lifecycle/NTC1 modes and host audio admission/resampling. See [Virtual Nano dual-core](virtual-nano-dual-core.md). The host panel displays the resulting 512 OLED bytes. Firmware input goes through virtual pins, so the selected build controls debouncing, labels and navigation. The host plays guest stereo audio admitted by the modeled CS43131 attenuation and mute state, resampled once from the source rate to 48 kHz, and mutes on focus loss.

The model targets OpenDAC player builds for the Echo Nano. It starts at Reset and skips the ROM loader and flash installation. The CPU implements the Thumb and Thumb-2 instructions used in the tested builds. Firmware that needs unsupported instructions or peripherals may stop or wait. Physical USB host enumeration, electrical behavior and real-time deadlines still need dedicated replays or hardware. Guest execution is budgeted in small slices. Slow hosts can run below real time.

## Offline regression

After building the integrated player, run the following without a device. The test compares the boot display with the independent USB mirror reference and drives the virtual controls.

```sh
cargo test --locked -p opendac-sim
# With the built linked player ELF:
NANO_RX="$(./scripts/player.sh path)" \
  cargo test --release --locked -p opendac-sim --test dual_core --test audible -- --ignored
cargo test --release --locked -p opendac-sim --test nano --test nano_endurance -- --ignored
# With the browser build, Playwright cache and the linked player ELF available
./scripts/nano-smoke.sh
```
