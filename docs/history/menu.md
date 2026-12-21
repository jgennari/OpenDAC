# Silent board menu

> The legacy and smaller Live menu builds below are historical. For new firmware use the current players. [Active builds](../build-map.md)

The [menu binary](../../board/src/bin/player.rs) boots into the shared OpenDAC home screen, reads the wheel and [ADC rocker](adc.md#corrected-menu-on-hardware), and serves Live Device over USB HID. It continues polling after the screen goes dark and remains usable over USB if the OLED is absent or fails. The normal board menu is silent and has no storage service or normal shutdown. The first interactive build ran on the same Nano as [hello](hello.md). Recovery after an arbitrary failed boot remains unverified.

See the [automated macOS deployment loop](pinned-deploy.md) for build, restore, Loader return and health checks.

## Live Device bench result

With the OLED disconnected on HW 1.0.0, macOS opened **EchoLab Live** and read
all 512 bytes of the Home screen. The hardware test advanced the selection by
one detent and reversed it. Revisions advanced from 1 to 2 to 3, the accepted
input count rose from 0 to 2, and the initial and final frames matched byte
for byte. The Mac app subsequently mirrored the Stereo Check screen. The
[software Loader round trip](../firmware/usb-loader-return.md#hardware-result) also worked.

Run the offline USB simulation with `cargo test --locked -p echolab-sim --test live_device -- --ignored`.
For the hardware check, leave the Nano on the default Home selection and
exit Live Device in the Mac app first. Only one process can claim the HID
connection at a time.

```sh
cargo test --locked -p echolab-sim --test live_device -- --ignored --nocapture
```

## Build and use Live Device

**Historical build recipe, removed in v0.3.0.** The legacy `live-player` menu and its scripts are retired. Use the [build map](../build-map.md) for the current `menu152-player` and `menu192-native` players; `echolab-xtask nano pack/verify` replaces the old slot scripts.

Live Device enumerates as **OpenDAC Live** (earlier builds use **EchoLab Live**) with VID:PID `1209:0001`. This is the shared, non-unique test PID for private bench use. Obtain an assigned PID before manufacturing, selling or distributing devices or shipping firmware for physical use. The [tagged release](../releases.md) includes this bench code for offline execution in Virtual Nano only. [pid.codes test PID](https://pid.codes/1209/0001/)

On macOS, connect a Nano running the candidate with a USB data cable. Choose **OpenDAC Nano** from the emulator’s upper-left target menu or run `cargo run --locked -p echolab-sim -- --live`. The window mirrors the Nano framebuffer and sends wheel and button events. Choose **Emulator** to restart the last local image. A headless Nano can use Live Device with no physical OLED attached.

Close the Live Device window before running either command.

```sh
cargo run --locked -p echolab-sim -- --live-log
cargo run --locked -p echolab-sim -- --live-loader
```

`--live-log` streams uptime, input count, frame revision, status flags including OLED health, and the DAC ID when available. The silent menu reports the DAC ID as unavailable. `--live-loader` explicitly requests an experimental reboot into Rockchip USB Loader. A HID acknowledgement confirms acceptance. Even a timeout can leave the reboot pending. Verify Loader enumeration separately and keep physical recovery available. [Loader return experiment](../firmware/usb-loader-return.md)

## Muted audio startup test

The optional `live-stream` menu runs a [100 ms generator test](../firmware/stream.md#muted-rx-proof)
once on boot, before USB initialization. The shorter `live-rx` variant uses
the original 480-frame table. Both keep the headphone stage powered down.
Leave the jack empty. The test restores the transmitter and releases the
codec controls before the menu starts. Continuous playback, USB polling
during audio, and [amplifier supply sequencing](../firmware/rails-policy.md) remain separate work.


The initial Live mirror holds the result until input. The four bytes sample
the receiver before TX, at startup, after the burst and after stop. Read
them before touching the controls. A confirmed DAC ID remains in diagnostics
even if a later step fails. In the Mac app, switch to local mode before
running the read-only check on the connected test image.

```sh
ECHOLAB_LIVE_RX=1 cargo test --locked -p echolab-sim --test live_device -- --ignored --nocapture
```

### HW 1.0.0 stream result

On 2026-12-16 the OLED-disconnected Nano booted the 26,644-byte
`live-stream` image twice. The primary slot SHA-256 was
`4efaf58857de62b28982348be39ec23640078e917b3a5a291a8aa8f497f45931`.
Full readback confirmed the secondary remained stock 1.6.0. Both boots
reported DAC ID `43 13 10`, PRE/ON/RUN/END `00 00 00 00`, frame revision 1,
zero inputs and framebuffer checksum `29c66f8a`. Between boots, the Live
command returned the device to USB Loader and the Mac read chip ID `C262`.

The result indicates no detected TX underrun or receiver framing error
during the burst. Unicorn independently checked all 9,600 channel words.
The hardware result cannot verify the waveform at the data pin, the
absolute sample frequency or analog output. The external supply controls
remain unverified. See the [offline rail policy](../firmware/rails-policy.md).

## Bench calibration

The primary slot at commit `b08aa22` matched SHA-256 `219ace0e1a672410c647c76652e006db7e3ac93704b6e0550287ec344d1e7f95`. The secondary slot matched the 1.6 backup. With wheel right and buttons down, the owner saw the entire menu upright. Rolling down moved backward. A brief wheel press entered the tone editor, rotation adjusted frequency, and holding returned home. One row took two detents.

The revised build rotates the framebuffer 180° before every transfer, leaving the OLED configuration alone. With the wheel on the left and buttons up, the same physical wheel rotation now moves the exposed edge the opposite way, so the decoder keeps its sign. The menu uses two edges per detent. The host verifier rotates its expected pixels separately and reverses the wheel during a transfer.

On 2026-12-16 the revised primary slot at `addc5e9` matched SHA-256 `67af01ec765579d3c8ce39eb536007ceb3dcf96328ea92165f9b2189288db011` and the secondary still matched stock. The owner confirmed upright text with wheel left and buttons up. One detent down moved from Sine Tone to Note to Hz and one up returned. Click entered the editor, turning adjusted the displayed frequency and a hold returned home. The device was USB-powered throughout. This test covered slow detents and reversal, leaving fast rotation, timeout behavior and battery operation to measure separately.

## Inputs

The candidate reads one GPIO2 external port snapshot per poll. It relies on inherited pin mux, direction and pulls. It never writes GPIO2, including the possible display reset on .15 and the possible power latch on .6. See the [1.6.0 board map](../hardware/board-map.md) for the evidence and the [controls model](../firmware/controls.md) for gesture handling.

| GPIO2 | Assumed meaning | Effect |
| --- | --- | --- |
| .14 and .15 | Wheel A and B | Each pair of successive edges in 00 → 01 → 11 → 10 → 00 advances one step. Reverse moves back. |
| .5 high | Wheel press | Short release selects. Holding for a nominal 550 ms goes back once. Rotation during a press consumes the click. |
| .1 low | Possible side Play key | Release sends Play. This can wake a blank screen. Playback requests have no audio backend. |

Logical gestures are OpenDAC choices. The side Play assignment and the precise hold threshold still need confirmation. A logical Back cannot override a hardware power hold. Each key must first appear released continuously for a nominal 10 ms, so a boot press cannot select on release. The decoder then debounces both edges for 10 ms. The wheel works independently of this startup gate.

## Timing and display

The binary uses [hello.ld](../../board/player.ld) and the same masked startup sequence as hello. The image starts at `0x03050000` with a 1 KiB vector table and a separate 4 KiB stack ending at `0x03004000`. A panic enters the fault loop. The legacy menu also enters it on a panel failure.

All register accesses are aligned 32-bit words.

| Address | Access |
| --- | --- |
| `0xe000ed08` | Set VTOR to `0x03050000`. |
| `0xe000e010`, `0xe000e014`, `0xe000e018` | Disable SysTick, load `0xffffff`, clear current, set control to 5 (core clock, no interrupt). Read current at every poll. |
| `0x50030050` | Read GPIO2 external levels. Only bits 1, 5, 14 and 15 affect input. |
| `0x40160000`, `0x40160004`, `0x40160050` | [Panel bus](../hardware/panel-bus.md) reads GPIO0 data, direction and levels. Writes affect only data and direction bits 24 and 25. |
| `0x5001000c` | Write `0x000f0000` once to select the two panel pads. |

The [USB handoff snapshot](../hardware/audio-hardware.md#loader-clock-and-pin-snapshot) indicates a nominal **48 MHz** system core. The menu uses 48 cycles per microsecond without reconfiguring the clock. The earlier 96-cycle assumption would have doubled the physical hold and timeout intervals on this clock. Elapsed time uses 24-bit modular subtraction and carries fractional microseconds and milliseconds forward. Polls must be less than one counter period apart (about 350 ms at 48 MHz). A slower core extends the real debounce, hold and screen timeout intervals. The default screen timeout is off.

The first frame uses the same 27 configuration writes and 16 page writes as hello. Later events and blanking trigger only the 16 page writes. Every 32nd GPIO0 direction write with SCL driven low also polls the inputs. The current transfer finishes from an immutable framebuffer while events update the shared UI for the next frame. Multiple changes may appear together. Rendering and page packing still have polling gaps. Fast edges can be missed, and the actual display and input timings remain unmeasured.

## Reproduce offline

**Historical checks.** The legacy `live-player` menu and its Python OLED verifier were retired in v0.3.0. The host model tests and native frame renderer remain available:

```sh
cargo test --offline --locked -p echolab-board --lib
cargo run --offline --locked -p echolab-board --bin menu -- select right
```

The native binary accepts a sequence of `left`, `right`, `select`, `back` and `play` events.

The RX limits include vectors. The original Live Device menu has a 32 KiB limit and the legacy menu has a 16 KiB limit. The separate [64 KiB builds](../firmware/firmware-size.md#64-kib-hardware-trial) reserve the last page for a startup test. Building the ELF, packaging the slot and running the legacy verifier require no Nano. Verifying USB enumeration, physical inputs, OLED visibility or Loader entry requires hardware.

## First hardware checks

Keep headphones disconnected. This build draws the interface and produces no audio. Start with USB power, release all buttons and note the wheel side and text orientation.

1. Check that the home screen is legible and stays lit for at least 20 seconds.
2. Turn one detent at a time in each direction. Record the direction, number of detents per row and any jumps on reversal.
3. Highlight Tone and briefly click the wheel. Check whether the editor opens and whether turning changes the displayed value.
4. Hold the wheel for about one second, then release. Check that it returns one level and stays there. Stop if a press restarts the device.
5. Record what a short Play press does. Leave the timeout off until the input mapping is confirmed.
6. Return to Loader, verify the actual slot contents, restore stock and verify both copies before a fresh battery boot.

A stationary display alone cannot distinguish missing input, wrong pin state, missed events and a stalled CPU. Report the last visible change and whether holding a key during rotation affects it.
