# USB DAC exit during active streaming

Tapping the side Play button while the host kept streaming produced this
[DAC1 snapshot](070-dac.md) on a physical Nano.

```text
[1,130882,6282336,0,50,85,240,0,1,0,6270038,26,1,0]
```

The visit recorded one start, 50 queue overflows, no underruns, and a
normal exit with error zero. Two [earlier Mac runs](../verification/v070-matrix.md#timing-comparison-and-dac-repeat)
ended the host stream first and reported zero overflows. At 48 stereo
frames per packet, the 256-frame ring fills to 240 frames and discards
those five packets when the next packet arrives. Fifty such resets would
discard 12,000 frames, or 250 ms at 48 kHz. The snapshot has no event
timestamps, so that arithmetic alone cannot locate the overflow window.

## Callback trace

The USB DAC callback feeds source PCM only while the route is active.
The codec calls the same idle callback once before unmute to check for a
cancellation. It calls it repeatedly during the muted shutdown guard
while the route services I²S with zeros. Before this change, the idle
callback polled USB and queued PCM before checking whether DAC mode was
still selected. During Play exit, the guard ignored the callback's
return value and the host could continue filling the ring without a PCM
consumer. The subsequent queue clear retained the overflow count.

The callback now services the controls and checks DAC selection before
polling for PCM. Once Play has selected Control, the remaining muted
callbacks return without accepting or rearming USB audio. The codec
mute, I²S zero fill, guard delays, route retirement and disconnect
still follow the existing sequence. The DAC1 layout and counter updates
are unchanged.

## Linked replay

The [Virtual Nano test](../../sim/tests/nano.rs) drives the side Play GPIO
during verified stereo playback and offers one 48-frame packet per modeled
millisecond for another 1,200 ms. The host keeps the streaming alternate
selected. The test checks for codec mute, TX retirement and readback of the
retained DAC1 record in Control.

On the baseline ELF from `cb3dc9e`, the host model delivered 37 packets
between the Play press and mute, then 213 more after mute. DAC1 recorded
43 overflows and no underruns. The 43 events at a 240-frame queue peak
account for 10,320 discarded frames. The difference from the 50 physical
events can depend on the duration and packet delivery of the muted guard.
The replay demonstrates the shutdown mechanism, and the physical snapshot
alone cannot assign each event to a specific interval.

```text
[1,807,38736,0,43,91,240,0,0,0,28289,52,1,0]
```

Run the linked replay and memory check from the worktree root with Rust
1.96.0.

```sh
export CARGO_BUILD_JOBS=4
./scripts/player.sh build
elf="$(./scripts/player.sh path)"
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf"
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test nano linked_usb_dac -- --ignored --nocapture
```

The fixed ELF accepted 594 packets, exactly 213 fewer than the baseline.
The model still delivered 37 packets after the press and before mute.
It delivered zero after mute, and DAC1 recorded zero overflows and zero
underruns. The steady window matched all expected stereo I²S slots.

```text
[1,594,28512,0,0,92,146,0,0,0,28312,52,1,0]
```

The macOS build with Apple Clang 21.0.0 passed the offline memory check.
Low RX free space went from 4,772 B to 4,768 B, leaving 20 B above the
4,748 B macOS requirement. The [Ubuntu baseline](070-dac.md#verification)
has 4,120 B free against a 4,096 B minimum. The new ELF was built on
macOS. Verification used linked digital replays without a physical Nano.

All 6 linked `nano` tests and all 7 linked `audible` tests passed. The
19 board USB personality tests and 7 host DAC qualifier tests also passed.
