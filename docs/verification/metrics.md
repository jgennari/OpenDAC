# Linked player memory metrics

CI and local distribution builds compare the linked player ELF against the previous release and report low RX headroom and Core A stack peaks. The distribution stores the comparison in `target/dist/firmware/player-size.json` and records its checksum in the manifest. Replay measurements appear under `player_metrics.player` in `target/dist/manifest.json`. Both measurements run offline. [CI workflow](../../.github/workflows/check.yml) · [Build map](../build-map.md#local-build-output)

## Run locally

Build the player, then measure the linked image. The optional second argument saves the replay TSV for manifest staging. The optional third argument saves the size comparison as JSON. The default prints both measurements to the console.

```sh
./scripts/player.sh build
./scripts/player-metrics.sh "$(./scripts/player.sh path)"
```

`verify-memory ELF` from `opendac-xtask` runs the static gate by itself. For a distribution build, the manifest writer requires the report and checks it against the staged image digest. It compares the player RX digest with `firmware/player.bin` and the ELF digest with `firmware/opendac-player.elf`. The record stores the ELF and RX digests, byte counts, gate thresholds and workload name. The flashable `.candidate` and local reports remain local.

## Linked size comparison

`player-size` measures the exact byte lengths of the file-backed `.text` and `.rodata` output sections, including padding inside those sections. Low RX free comes from the linked memory gate. Vectors, exception index records, inter-section alignment and the startup proof also occupy the image. The fixed-size RX segment includes padding through the proof page, so the download size stays at 196,608 bytes even when low RX use changes.

Feature estimates group sized ELF symbols by module and recognizable function or table names. The estimate includes compiler-generated code and constants where the symbol name identifies a feature. Bytes with conflicting symbol owners, unmatched symbols, anonymous literals or padding fall under Other or unattributed. Identical aliases count once. Link-time optimization can inline work into a different module, so the estimates describe linked symbol ownership and cannot predict the bytes freed by removing a feature. The feature rows add up to the two section totals.

The console flags the five largest changed rows, ranked by absolute code plus absolute constant delta. Growth and savings both qualify. The JSON lists every row in the same order and records the two images’ ELF and RX digests. Positive deltas mean an increase in the named measurement. For free space, a positive delta means more headroom. Feature deltas are informational. The existing low RX and stack gates still determine pass or fail.

### v0.5.6 release baseline

The baseline records 163,286 code bytes, 23,892 constant bytes and 4,292 bytes of low RX headroom. It comes from the unstripped `player-elf` artifact of the tagged release run at `4ff26b29a16f042e5bf7d9573fb15764afc94961`. The ELF SHA-256 is `7b4c5d54f5319a5906351fe927d5123f2c7c7ce7802ff9db754fe19d6f34086b`. The extracted 196,608 RX bytes match the published ZIP’s binary byte for byte with SHA-256 `6aa9113af9924b1996ea85ada20f36b2d2a663b011e5716721c5433c2e14324a`. Compiler and host differences can contribute to deltas. A macOS rebuild of the tagged sources produced a different RX digest. [Release run](https://github.com/jgennari/OpenDAC/actions/runs/51344606998) · [Published release](https://github.com/jgennari/OpenDAC/releases/tag/v0.5.6) · [Checked-in snapshot](../../xtask/data/player-size-v0.5.6.tsv)

To reproduce or refresh the baseline while the CI artifact is retained, download the tagged run’s ELF and the published player ZIP with its checksum. Check the ZIP checksum and compare its raw player with the RX bytes produced by `package-player` from that ELF. Then generate the snapshot from the linked ELF.

```sh
cargo run --offline --locked -p opendac-xtask -- player-size path/to/player --snapshot
```

When advancing the comparison to the next published release, update the baseline version, commit, snapshot and verification assertions together. Keep the baseline fixed during the development cycle so changes remain comparable. [Comparison implementation](../../xtask/src/player_size.rs)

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
