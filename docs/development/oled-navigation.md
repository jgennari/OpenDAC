# OLED navigation during playback

The player sends up to four OLED bytes per foreground pass. It checks audio every 16 low-clock GPIO writes (about once per byte), including during the final bank switch. This leaves the bus edge delays and ACK checks intact. A failed transfer stops the burst immediately. The next pass services storage, USB and due controls. Pause keeps the transport running on silence and uses the same path.

## Virtual Nano

On the 44.1 kHz FLAC fixture, elapsed simulated milliseconds from input enqueue to the first complete destination screen were:

| Transport | Wheel across page | Wheel within page | Rocker including 45 ms hold |
| --- | ---: | ---: | ---: |
| Playing | 125.50 | 129.00 | 201.50 |
| Paused | 125.00 | 121.25 | 194.25 |

For comparison, v0.5.11 took 209.75 and 208.50 ms for the two playing wheel steps, and 203.50 and 195.25 ms when paused. The earlier paused probe matched the list rows. The regression test also checks the paused header. It allows 170 ms per wheel step and another 45 ms for the rocker hold. It rejects partial transitions, sampled audio gaps, nonzero paused samples, faults and underruns.

With Rust and the flac CLI installed, run from the repository root:

```sh
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release -p opendac-sim --test nano_endurance flac_navigation_latency -- --ignored --exact --nocapture
```

To repeat on a qualified device, play a track in Files, hold the wheel to browse, and turn through a folder page boundary. Repeat after pausing from Now Playing. Physical display latency and audio continuity still need hardware measurements.
