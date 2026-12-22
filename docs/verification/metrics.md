# Linked player memory metrics

The CI jobs report low-RX headroom and Core A stack peaks from the linked player ELF. The local distribution build records these metrics under `player_metrics.player` in `target/dist/manifest.json`. The measurement runs offline and needs only the ELF and the Rust simulator dependencies. [CI workflow](../../.github/workflows/check.yml) · [Build map](../build-map.md#local-build-output)

## Run locally

Build the player, then measure the linked image. The optional final argument to the metrics command saves one tab-separated record for manifest staging. The default prints the measurements and gate thresholds to the console.

```sh
./scripts/player.sh build
./scripts/player-metrics.sh "$(./scripts/player.sh path)"
```

`verify-memory ELF` from `opendac-xtask` runs the static gate by itself. For a distribution build, the manifest writer requires the report and checks it against the staged image digest. It compares the player RX digest with `firmware/player.bin` and the ELF digest with `firmware/opendac-player.elf`. The record stores the ELF and RX digests, byte counts, gate thresholds and workload name. The flashable `.candidate` and local reports remain local.

## What the gates measure

- **Low RX.** The verifier subtracts the highest end address of an allocated low-RX section from the start of `.high_page`. This counts only contiguous trailing space available before the proof page. The minimum is 4,096 bytes for the 192 KiB player, preserving a full page for growth.
- **MSP and PSP.** The simulator samples both Core A SP banks after every executed instruction and exception entry, starting from Reset. It records the maximum downward displacement from each stack top, including reserved but unwritten frames and the IRQ frame on PSP. An out-of-range pointer fails the replay. The PSP reset value is ignored until startup initializes it. Both banks must show nonzero use and retain at least 256 bytes within their 4,096-byte MSP and 8,192-byte PSP reservations. The replay also checks the existing stack-floor canaries after playback.
- **Coverage.** The workload boots the linked player, navigates a modeled SD card, plays 96 kHz FLAC with IRQ DMA, pauses, resumes through EOF, stops another play with Back, reads the framebuffer over USB Control and restarts to EOF in the same boot. It validates the digital PCM and playback behavior along the way. The peaks apply to that simulator workload. USB DAC and File mode, other formats, fault paths and Core B's stack are outside this measurement. It provides no worst-case stack bound, physical timing or measured analog output.

## v0.4.0 baseline and v0.5.0 unified single binary

The historical v0.4.0 baseline used separate profiles at `63bb180`:

| Profile | RX bytes | Low RX free | Core A MSP peak | Core A PSP peak |
| --- | ---: | ---: | ---: | ---: |
| Virtual Nano (historical v0.4.0) | 155,648 | 60 | 112 / 4,096 | 3,712 / 8,192 |
| Hardware (historical v0.4.0) | 196,608 | 36,024 | 112 / 4,096 | 3,688 / 8,192 |

In v0.5.0, OpenDAC dropped the 152 KiB vs. 192 KiB split and unified all builds onto the single 192 KiB player binary for both emulator and Echo Nano HW 1.0.0. [Firmware size limits](../firmware/firmware-size.md#what-limits-rx-size) · [Player build recipe](../../xtask/src/player.rs)
