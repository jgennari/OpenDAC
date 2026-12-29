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

Run from the repository root. To compare builds, set NANO_RX to a saved player ELF instead.

```sh
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" \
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

## Integrated v0.5.15 simulation

The linked ELF with SHA-256 `d60f9eb3928f18bfd23f63d9a5f07123c1d37365d55fab531ffbdde2f59b2ce8` measured 50 ms for Pause, 60 ms for Resume, 940 ms for track switch and 880 ms for Stop. Track switch took 9 ms longer than the baseline in this workload. The other three observations matched. All four persisted through the 100 ms follow-up.

The [memory replay](../verification/metrics.md) measured 4,640 bytes free in low RX, down 784 bytes from the local v0.5.14 baseline. The Core A peaks stayed at 112 bytes for MSP and 6,464 bytes for PSP. Physical measurements of the new firmware remain pending.
