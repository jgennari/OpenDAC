# Connected Device

Choose **Connected Device** from the emulator's **Target** menu to mirror the
physical Nano's OLED and send wheel and button input. On the Nano, **USB Control**
is the default USB mode. The USB DAC and USB File modes and their return to USB
Control use the existing menu behavior.

Build and open the desktop app with
`cargo run --locked -p opendac-sim -- --device`. The desktop HID commands work
on macOS, Windows, and Linux. Connect one supported Nano with a USB data cable.

| Flag | Purpose |
| --- | --- |
| `--device` | Open Connected Device directly |
| `--device-log` | Stream diagnostic readings |
| `--device-health` | Check USB responsiveness and OLED frame consistency |
| `--device-size` | Read the boot-time memory size report |
| `--device-dma` | Read the DMA snapshot |
| `--device-loader` | Request a reboot into USB Loader |

USB Loader is an explicit reboot request. A HID acknowledgement confirms
acceptance. Check Loader enumeration separately when using the command.

In the browser, Connected Device requires WebHID on HTTPS or localhost.
The USB picker still shows **OpenDAC Live** or **EchoLab Live**, depending on
the installed firmware. Both identities, HID report framing, and command codes
are preserved.

## Validation

- Run `cargo test --locked -p opendac --lib usb_` for the USB menu and OLED
  layout checks.
- Run `cargo test --locked -p opendac-sim --bin opendac-sim` for mocked desktop
  transport and input routing, then `cargo test --locked -p opendac-sim --test
  headless` for CLI argument handling.
- Run `./scripts/web.sh` followed by `./scripts/web-smoke.sh` for Chromium
  coverage of the mocked WebHID chooser, compatible product names, and
  disconnect and reconnect behavior.
- With a local linked player ELF, run `NANO_RX=PATH cargo test --release --locked
  -p opendac-sim --test audible device_ep0_enumerates_and_ntc1_modes_round_trip
  -- --ignored --exact` to check USB enumeration and control transactions in
  Virtual Nano. This simulation provides digital protocol coverage.
