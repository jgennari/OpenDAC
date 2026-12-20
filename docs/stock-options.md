# Reusing the Nano 1.6.0 audio code

> The generated live-stock image in this record is historical. Saved trace comparison is independent of that build. [Active builds](build-map.md)

**Research fixtures only.** The [firmware roadmap](../ROADMAP.md) uses stock as a behavioral reference. Production builds must remain independent. Keep EchoLab Live as the development firmware. The extracted codec code fits beside the saved menu in an offline model. The hybrid gives us a second way to test sample generation under the stock layout. Installing that image would give up our demonstrated Live control path.

Run `./scripts/stock-options.sh` from the repository root. Optional arguments are the pinned 1.6.0 slot and the menu ELF, in that order. The defaults use the local backup path and `target/deploy/menu.elf`. The script uses the board Python environment with Capstone, Unicorn and pyelftools, Clang with ARM support, and the two local decoded loader fixtures in `target/ref`. It creates a fresh directory under `target/stock-options.*` with the slice, memory and USB reports. Firmware changes exist only in process memory. No connected device is required.

## Calling the stock routines from Live

The [layout check](driver-layout.md) deliberately returns a conflict. Both the menu and stock M0 start at 0x03050000. The original startup address lies inside the menu. The wrapper requires the explicit conflict result so a crashed checker cannot count as a pass.

The [isolated driver](driver-slice.md) runs the original startup and the M33 shutdown callback with synthetic state and intercepted service calls. The [relocation test](../board/research/driver_relocate.py) asks a narrower question. Can the codec instructions run at new addresses while the full menu stays in place?

- It copies the M0 startup, power-down, read and write code and referenced literals after the validated ELF load segment. It preserves local branch distances, rewrites calls and tail branches, and redirects the settings and driver-state pointers. External services go to emulator traps.
- A fresh memory map holds the menu and relocated routines in read-only executable memory plus one writable page for synthetic globals and stack. The menu is present but never scheduled. The bottom of its stack reservation is borrowed for the test. Production code needs explicitly owned state and a stack budget including interrupts.
- Across six filter inputs, two gain inputs and three balance inputs, the emulator compares every startup event with the original-address replay. It then checks the four power-down writes including their call sites. The M33 callback, GPIO cleanup and stock stream management are outside this relocated subset.
- With the saved 28,264-byte Live build the test adds 1,678 bytes including padding, literal gaps and traps. That leaves 2,826 of 32,768 bytes. The observed 80-byte simulated stack peak excludes service implementations and concurrent Live activity.

## Linked Live recording test

Run `./scripts/stock-live.sh` with the same local stock backup, Python environment and the Rust `thumbv7m-none-eabi` target. An optional first argument overrides the slot path. The script builds a separate `live-stock` menu under `target/live-stock-verify`. It generates assembly from the pinned local slot in Cargo's build directory. Keep that assembly and the linked ELF local. The script does not package, install or reset anything on USB.

The [generator](../board/research/stock_asm.py) replaces the relocation test's service traps with Thumb branches. A small wrapper preserves the caller's stack alignment and passes the service index and saved argument frame to the Rust recorder (historical source: `../board/src/bin/menu/stock.rs`). The recorder owns 768 bytes starting at 0x03003000, leaving 3,328 bytes above it for stack. The linked test image used 30,848 bytes of RX, leaving 1,920 bytes. The isolated linked call used 160 bytes of stack in emulation. That excludes its caller and the Live menu. The sustained test watches for writes into the recorder after menu startup.

At boot, the stock routines run once against synthetic GPIO, delays and codec state. Filter 0, gain 0 and balance 12 produce 65 events including the four power-down writes. The firmware checks a word checksum over those events and compares the 15 format writes individually to the Rust receiver's `codec::FORMAT`. Only after success does the existing muted Live path attempt DAC identification, mute checks and receiver setup using its own allowlisted operations. No stock transaction goes directly to the hardware. The recorder's shutdown completes **before** the muted receiver starts. The receiver continues to use its existing cleanup path.

The [linked verifier](../board/research/stock_link_verify.py) compares 36 settings against the stock emulator and injects failures into the first write, first selector, first receive and last shutdown write for each case. Stock still calls receive after a selector failure. The adapter remembers the error even if the receive succeeds. The boot failure test (historical source: `../board/hello/stock_failure_verify.py`) injects a failed first transfer and separately corrupts a format value. Each must show error E1, leave the DAC ID absent, reject muted Start and allow USB control and Loader return. The normal Live tests cover early stop, 144,000-frame completion and gain mismatch.

This tests the control flow with synthetic replies. Real delays, supply state, external isolation, stream teardown through M33 and physical amplifier shutdown remain unverified. The [rail policy](rails-policy.md) still applies before any physical amplifier action.

## Stock playback with custom PCM

The [hybrid test](hybrid-pcm.md) inserts a small stereo sine generator into two conversion paths. It checks sample words and buffer boundaries and replays the loader to the reset entry. It leaves the stock UI in place. The combined check repeats the isolated driver test and [USB checks](hybrid-usb.md) on the modified bytes and compares them with stock. That comparison covers the inspected paths only.

Phase restarts per buffer. A 32-frame period works continuously for 480 and 512 frames, but a 2,044-frame block leaves a 28-frame phase remainder. Establish which buffers actually reach DMA before adding persistent phase state. The stock USB storage overlay also overlaps playback data. The stock Audio Class configuration advertises Consumer Control HID. Live commands, a screen mirror and a reliable software return to Loader remain separate work for the hybrid. Keep it offline until a recovery path is demonstrated.
