# Virtual Nano USB DAC telemetry

From the repository root, point `NANO_RX` at a linked Nano player ELF with
[DAC1 support](070-dac.md). For sibling development worktrees, run:

```sh
NANO_RX="$PWD/../EchoLab-070-dac/target/player/thumbv7m-none-eabi/release/player" \
  cargo test --release -p opendac-sim --test nano linked_usb_dac -- --ignored
```

- `linked_usb_dac_pcm_and_panel` retains the wire PCM, gain ramp, panel,
  alternate setting, bus reset, timeout and retry checks. After returning to
  USB Control, it checks the session totals, the final exit reason and a
  stable snapshot across repeated reads and a rejected HID request.
- `linked_usb_dac_steady_telemetry` starts on a fresh Nano and verifies the
  zeroed boot report, malformed USB OUT accounting, accepted packet and frame
  totals, queue and drift bounds, and the timeout reason and error code after
  leaving DAC mode without retrying.

The replay uses virtual USB transactions and I²S slots. Queue and output
bounds include the firmware's route startup and packet starvation at the end
of the stream. The virtual clocks and host packet schedule provide a
repeatable stimulus. The steady case adds one stereo frame every eight USB
frames to exercise drift removals at a slightly faster host delivery rate.
Physical USB timing, oscillator drift and analog output require separate
measurements.
