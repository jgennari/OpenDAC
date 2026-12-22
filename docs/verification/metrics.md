# Linked player memory metrics

The Virtual Nano and hardware CI jobs report low-RX headroom and Core A stack peaks from their linked ELFs. Both local distribution build modes record the same metrics under `player_metrics.virtual` and `player_metrics.hardware` in `target/dist/manifest.json`. The measurement runs offline and needs only the ELFs and the Rust simulator dependencies. [CI workflow](../../.github/workflows/check.yml) · [Build map](../build-map.md#local-build-output)

## Run locally

Build the standard profiles, then measure each linked image. The optional final argument to the metrics command saves one tab-separated record for manifest staging. The default prints the measurements and gate thresholds to the console.

```sh
./scripts/player.sh virtual build
./scripts/player.sh hardware build --elf-only
./scripts/player-metrics.sh virtual "$(./scripts/player.sh virtual path)"
./scripts/player-metrics.sh hardware "$(./scripts/player.sh hardware path)"
```

`verify-memory ELF --profile virtual|hardware` from `opendac-xtask` runs the static gate by itself. For a distribution build, the manifest writer requires both reports and checks each against the staged image digest. It compares the Virtual Nano RX digest with `firmware/player.bin` and the hardware ELF digest with `firmware/opendac-hardware.elf`. Both profiles record the ELF and RX digests, byte counts, gate thresholds and workload name. The hardware ELF and local reports remain local.

## What the gates measure

- **Low RX.** The verifier subtracts the highest end address of an allocated low-RX section from the start of `.high_page`. This counts only contiguous trailing space available before the proof page. The minimum is 4 bytes for Virtual Nano and 4,096 bytes for hardware. The Virtual Nano floor is a fit gate close to the existing link budget. The hardware floor preserves a full page for growth.
- **MSP and PSP.** The simulator samples both Core A SP banks after every executed instruction and exception entry, starting from Reset. It records the maximum downward displacement from each stack top, including reserved but unwritten frames and the IRQ frame on PSP. An out-of-range pointer fails the replay. The PSP reset value is ignored until startup initializes it. Both banks must show nonzero use and retain at least 256 bytes within their 4,096-byte MSP and 8,192-byte PSP reservations. The replay also checks the existing stack-floor canaries after playback.
- **Coverage.** The workload boots the linked player, navigates a modeled SD card, plays 96 kHz FLAC with IRQ DMA, pauses, resumes through EOF, stops another play with Back, reads the framebuffer over USB Control and restarts to EOF in the same boot. It validates the digital PCM and playback behavior along the way. The peaks apply to that simulator workload. USB DAC and File mode, other formats, fault paths and Core B's stack are outside this measurement. It provides no worst-case stack bound, physical timing or measured analog output.

## v0.4.0 baseline and budget decision

These results use the firmware sources at `63bb180`, built on Apple silicon with Rust 1.96.0 and Apple Clang 21.0.0. Code generation and link layout may vary with the toolchain or with later firmware changes.

| Profile | RX bytes | Low RX free | Core A MSP peak | Core A PSP peak |
| --- | ---: | ---: | ---: | ---: |
| Virtual Nano | 155,648 | 60 | 112 / 4,096 | 3,712 / 8,192 |
| Hardware | 196,608 | 36,024 | 112 / 4,096 | 3,688 / 8,192 |

Keep the 152 KiB stock-M0 window for Virtual Nano in v0.4.0. The existing Virtual Nano recipe already tunes the board crate for size separately from hardware. The linked Virtual Nano image fits with little margin, and preserving the public window keeps the existing image and proof-page layout. The hardware profile keeps its private 192 KiB window and current optimization settings. Revisit a separate simulator size budget when a representative shared change exhausts the Virtual Nano margin and the public image consumers can be tested against a larger window. [Firmware size limits](../firmware/firmware-size.md#what-limits-rx-size) · [Player build recipe](../../xtask/src/player.rs)
