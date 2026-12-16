# Silent menu candidate

The [menu binary](../board/src/bin/menu.rs) boots directly into the shared EchoLab home screen. The first interactive build ran on the same Nano as [hello](hello.md). The baseline menu has no audio, storage, USB, ADC, charging, power control or normal exit. The [rocker build](adc.md#corrected-menu-on-hardware) adds ADC input. It polls even when the screen goes dark. Recovery after a failed boot remains unverified.

## Bench calibration

The primary slot at commit `b08aa22` matched SHA-256 `219ace0e1a672410c647c76652e006db7e3ac93704b6e0550287ec344d1e7f95`. The secondary slot matched the 1.6 backup. With wheel right and buttons down, the owner saw the entire menu upright. Rolling down moved backward. A brief wheel press entered the tone editor, rotation adjusted frequency, and holding returned home. One row took two detents.

The revised build rotates the framebuffer 180° before every transfer, leaving the OLED configuration alone. With the wheel on the left and buttons up, the same physical wheel rotation now moves the exposed edge the opposite way, so the decoder keeps its sign. The menu uses two edges per detent. The host verifier rotates its expected pixels separately and reverses the wheel during a transfer.

On 2026-12-16 the revised primary slot at `addc5e9` matched SHA-256 `67af01ec765579d3c8ce39eb536007ceb3dcf96328ea92165f9b2189288db011` and the secondary still matched stock. The owner confirmed upright text with wheel left and buttons up. One detent down moved from Sine Tone to Note to Hz and one up returned. Click entered the editor, turning adjusted the displayed frequency and a hold returned home. The device was USB-powered throughout. This test covered slow detents and reversal, leaving fast rotation, timeout behavior and battery operation to measure separately.

## Inputs

The candidate reads one GPIO2 external port snapshot per poll. It relies on inherited pin mux, direction and pulls. It never writes GPIO2, including the possible display reset on .15 and the possible power latch on .6. See the [1.6.0 board map](board-map.md) for the evidence and the [controls model](controls.md) for gesture handling.

| GPIO2 | Assumed meaning | Effect |
| --- | --- | --- |
| .14 and .15 | Wheel A and B | Each pair of successive edges in 00 → 01 → 11 → 10 → 00 advances one step. Reverse moves back. |
| .5 high | Wheel press | Short release selects. Holding for a nominal 550 ms goes back once. Rotation during a press consumes the click. |
| .1 low | Possible side Play key | Release sends Play. This can wake a blank screen. Playback requests have no audio backend. |

Logical gestures are EchoLab choices. The side Play assignment and the precise hold threshold still need confirmation. A logical Back cannot override a hardware power hold. Each key must first appear released continuously for a nominal 10 ms, so a boot press cannot select on release. The decoder then debounces both edges for 10 ms. The wheel works independently of this startup gate.

## Timing and display

The binary uses [hello.ld](../board/hello.ld) and the same masked startup sequence as hello. The image starts at `0x03050000` with a 1 KiB vector table and a separate 4 KiB stack ending at `0x03004000`. A panel failure or panic enters the fault loop. Successful startup continues polling.

All register accesses are aligned 32-bit words.

| Address | Access |
| --- | --- |
| `0xe000ed08` | Set VTOR to `0x03050000`. |
| `0xe000e010`, `0xe000e014`, `0xe000e018` | Disable SysTick, load `0xffffff`, clear current, set control to 5 (core clock, no interrupt). Read current at every poll. |
| `0x50030050` | Read GPIO2 external levels. Only bits 1, 5, 14 and 15 affect input. |
| `0x40160000`, `0x40160004`, `0x40160050` | [Panel bus](panel-bus.md) reads GPIO0 data, direction and levels. Writes affect only data and direction bits 24 and 25. |
| `0x5001000c` | Write `0x000f0000` once to select the two panel pads. |

The [USB handoff snapshot](audio-hardware.md#loader-clock-and-pin-snapshot) indicates a nominal **48 MHz** system core. The menu uses 48 cycles per microsecond without reconfiguring the clock. The earlier 96-cycle assumption would have doubled the physical hold and timeout intervals on this clock. Elapsed time uses 24-bit modular subtraction and carries fractional microseconds and milliseconds forward. Polls must be less than one counter period apart (about 350 ms at 48 MHz). A slower core extends the real debounce, hold and screen timeout intervals. The default screen timeout is off.

The first frame uses the same 27 configuration writes and 16 page writes as hello. Later events and blanking trigger only the 16 page writes. Every 32nd GPIO0 direction write with SCL driven low also polls the inputs. The current transfer finishes from an immutable framebuffer while events update the shared UI for the next frame. Multiple changes may appear together. Rendering and page packing still have polling gaps. Fast edges can be missed, and the actual display and input timings remain unmeasured.

## Reproduce offline

Use the [board environment](../board/README.md) with the Thumb target, Unicorn and pyelftools. From the repository root run

```sh
cargo test --offline --locked -p echolab-board --lib
PYTHON=target/board-venv/bin/python ./board/menu/check.sh
```

The [verifier](../board/menu/verify.py) executes the release ELF against synthetic GPIO and SysTick inputs and compares decoded OLED packets with a native Rust reference. To print one 512-byte frame in hex, run `cargo run --offline --locked -p echolab-board --bin menu -- select right`. The native binary accepts a sequence of `left`, `right`, `select`, `back` and `play` events.

For an offline slot build and comparison against the ELF, run `PYTHON=target/board-venv/bin/python ./scripts/menu.sh`. The 16 KiB RX limit includes vectors. The generated file under `target/` is an experimental slot image. These checks cannot establish the loader's actual handoff state, panel visibility or electrical behavior.

## First hardware checks

Keep headphones disconnected. This build draws the interface and produces no audio. Start with USB power, release all buttons and note the wheel side and text orientation.

1. Check that the home screen is legible and stays lit for at least 20 seconds.
2. Turn one detent at a time in each direction. Record the direction, number of detents per row and any jumps on reversal.
3. Highlight Tone and briefly click the wheel. Check whether the editor opens and whether turning changes the displayed value.
4. Hold the wheel for about one second, then release. Check that it returns one level and stays there. Stop if a press restarts the device.
5. Record what a short Play press does. Leave the timeout off until the input mapping is confirmed.
6. Return to Loader, verify the actual slot contents, restore stock and verify both copies before a fresh battery boot.

A stationary display alone cannot distinguish missing input, wrong pin state, missed events and a stalled CPU. Report the last visible change and whether holding a key during rotation affects it.
