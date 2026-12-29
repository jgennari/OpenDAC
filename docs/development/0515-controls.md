# Player control latency in Virtual Nano

The ignored `player_control_latency` test boots the linked Player ELF, opens Files on virtual SD, and starts the first of two deterministic four-second stereo WAVs at 48 kHz. The second track swaps the first track's channels, so its samples identify the switch on the simulated I²S wire. Both tracks are long enough to keep the timed actions away from natural EOF.

| Action | Modeled input | First observed result |
| --- | --- | --- |
| Pause | Play tap | Nonempty, all-zero I²S block with TX still enabled |
| Resume | Play tap | Full block matching the first track's stereo pattern |
| Track switch | Next rocker | Full block matching the second track's stereo pattern |
| Stop | Play hold | Empty I²S block with TX disabled |

Timing starts at input enqueue and uses the 48 MHz model cycle counter. The linked guest handles the virtual GPIO and ADC gestures, so the result includes modeled input polling, debounce and any gesture hold before dispatch. The test samples blocks at roughly 1 ms intervals, requires each result within 1,000 ms, and verifies that it persists for another 100 ms. Startup and the persistence checks are excluded from the printed latencies. The timeout checks that each transition occurs. The baseline values describe a single run and do not set tighter performance limits.

The observations cover simulated digital output for one WAV sequence and input phase. They do not measure OLED update latency, codec power-down completion, physical buttons, real SD timing, or analog output. A block can straddle a transition, so the reported sample boundary is coarser than the underlying change.

## Reproduce

With the existing linked v0.5.14 ELF in the parent checkout, run from the benchmark worktree root:

```sh
NANO_RX="$(cd /Users/joey/Source/EchoLab && ./scripts/player.sh path)" \
  cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  player_control_latency -- --ignored --exact --nocapture
```

## v0.5.14 baseline

The linked ELF had SHA-256 `47750dbbb663af3d953d3b85b118e5b6d872482b3fafe0efb7f0f40c008d80da`.

| Action | Simulated latency (ms) |
| --- | ---: |
| Pause | 50.00 |
| Resume | 60.00 |
| Track switch | 931.00 |
| Stop | 880.00 |
