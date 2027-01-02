# Linked player memory metrics

CI and local distribution builds compare the linked player ELF against v1.0.1 and report executable region budgets and Core A stack peaks. The distribution stores the comparison in `target/dist/firmware/player-size.json` and records its checksum in the manifest. Replay measurements appear under `player_metrics.player` in `target/dist/manifest.json`. Both measurements run offline. [CI workflow](../../.github/workflows/check.yml) · [Build map](../build-map.md#local-build-output)

## Run locally

Build the player, then measure the linked image. The optional second argument saves the replay TSV for manifest staging. The optional third argument saves the size comparison as JSON. The default prints both measurements to the console.

```sh
./scripts/player.sh build
./scripts/player-metrics.sh "$(./scripts/player.sh path)"
```

`verify-memory ELF` from `opendac-xtask` runs the static gate by itself. Distribution builds generate the size report from the staged player ELF. The manifest includes the size report among its checksummed artifacts and verifies the replay record against the staged ELF and complete `firmware/player.bin` slot. The replay record stores both digests, byte counts, gate thresholds and workload name. The flashable `.candidate` and local reports remain local.

## Linked size comparison

`player-size` measures the exact byte lengths of the file-backed `.text` and `.rodata` output sections, including padding inside those sections. Low RX free comes from the linked memory gate. Vectors, exception index records, inter-section alignment and the startup proof also occupy the image. The fixed-size resident RX segment includes padding through the proof page. In the v1.0.1 image it occupies 229,376 bytes of the 11 MiB slot.

Feature estimates group sized ELF symbols by module and recognizable function or table names. The estimate includes compiler-generated code and constants where the symbol name identifies a feature. Bytes with conflicting symbol owners, unmatched symbols, anonymous literals or padding fall under Other or unattributed. Identical aliases count once. Link-time optimization can inline work into a different module, so the estimates describe linked symbol ownership and cannot predict the bytes freed by removing a feature. The feature rows add up to the two section totals.

The console flags the five largest changed rows, ranked by absolute code plus absolute constant delta. Growth and savings both qualify. The JSON lists every row in the same order and records the two images’ ELF and RX digests. Positive deltas mean an increase in the named measurement. For free space, a positive delta means more headroom. Feature deltas are informational. The existing low RX and stack gates still determine pass or fail.

### Executable regions

The console and JSON report executable budgets independently of feature attribution. Each row gives the region start, the linked end of used bytes, the physical window, the populated span and the policy limit. Addresses are half-open. JSON stores numeric addresses and signed deltas for the byte quantities under `memory_regions`.

| Region | Used span | Physical window and policy |
| --- | --- | --- |
| Resident low RX | Resident load base through the last allocated section below the proof page, including vectors, checksum, exception index and alignment | Ends at the proof page. The low RX gate reserves the final 4,096 bytes. |
| Resident proof | Exact `.high_page` section | Fixed 4,096-byte page. |
| Core A extension | Extension load base through `__core_a_extension_used_end` | The complete extension load segment, including its zero-filled suffix. |
| CAL retained | Validated embedded decoder span from `__cal_rx_source` through `__cal_rx_limit` | Ends at the extension base. The full retained slot is populated by the Loader. |
| CAL runtime | Copy described by `__cal_rx_base` through `__cal_rx_end` | Physical window ends at the mount catalog. Decoder growth is limited by the runnable copy's retained slot in SYSRAM0. |

Physical free bytes are the difference between the physical window and the used span. A fixed-size load may still populate those bytes with padding. Policy free bytes are the difference between the policy limit and the used span. The 32 KiB SYSRAM1 Loader margin in the v1.0.1 layout lies beyond the resident image. The runtime CAL window excludes the mount catalog and its trailing HIGHRAM1 guard. These are static address calculations. Hardware ownership and timing require separate evidence. [Memory map](../firmware/memory-map.md#executable-ranges)

The older unified layout can have a CAL mirror row for its fixed copy of resident low RX. Reports omit split-only rows when the ELF contains no split regions. A comparison with a snapshot that lacks a matching row uses JSON `null` for baseline bytes and deltas.

### v1.0.1 release baseline

The default baseline comes from the verified, clean local macOS arm64 distribution at tagged commit `fa3fb5ecea403d77e5510c5c6ae1cd5ac5d7ca23`. The player ELF SHA-256 is `517e8b50b009007afda890e6c0a482ec3bc65768b45404d980f35505d2fddbe9`. Resident RX SHA-256 is `f6ab0f5bb2b2640ee09e134015dce44db30b0e72f90b7b2ad672eb8353f97557`. The staged 11 MiB player slot SHA-256 is `96bf380b0c6378115bc5e2f7d8f3d2a7b79bec28ded6b8b2140e2c592031041e`. [Checked-in snapshot](../../xtask/data/player-size-v1.0.1.tsv)

| Region | Used (B) | Physical capacity (B) | Physical free (B) | Policy free (B) |
| --- | ---: | ---: | ---: | ---: |
| Resident low RX | 220,240 | 225,280 | 5,040 | 944 |
| Resident proof | 4,096 | 4,096 | 0 | 0 |
| Core A extension | 38,960 | 40,960 | 2,000 | 2,000 |
| CAL retained | 45,160 | 57,344 | 12,184 | 12,184 |
| CAL runtime | 45,160 | 94,208 | 49,048 | 12,184 |

After checking the verified distribution manifest and the ELF digest, generate the extended snapshot with:

```sh
cargo run --offline --locked -p opendac-xtask -- player-size path/to/opendac-player.elf --budget-snapshot
```

`--snapshot` keeps the original section and feature TSV format. When advancing the baseline, update the version, commit, snapshot and verification assertions together. [Comparison implementation](../../xtask/src/player_size.rs)

### v0.5.6 release baseline

Use `player-size ELF --baseline v0.5.6` for historical comparisons with the original section and feature snapshot.

The baseline records 163,286 code bytes, 23,892 constant bytes and 4,292 bytes of low RX headroom. It comes from the unstripped `player-elf` artifact of the tagged release run at `4ff26b29a16f042e5bf7d9573fb15764afc94961`. The ELF SHA-256 is `7b4c5d54f5319a5906351fe927d5123f2c7c7ce7802ff9db754fe19d6f34086b`. The extracted 196,608 RX bytes match the published ZIP’s binary byte for byte with SHA-256 `6aa9113af9924b1996ea85ada20f36b2d2a663b011e5716721c5433c2e14324a`. Compiler and host differences can contribute to deltas. A macOS rebuild of the tagged sources produced a different RX digest. [Release run](https://github.com/jgennari/OpenDAC/actions/runs/51344606998) · [Published release](https://github.com/jgennari/OpenDAC/releases/tag/v0.5.6) · [Checked-in snapshot](../../xtask/data/player-size-v0.5.6.tsv)

To reproduce or refresh the baseline while the CI artifact is retained, download the tagged run’s ELF and the published player ZIP with its checksum. Check the ZIP checksum and compare its raw player with the RX bytes produced by `package-player` from that ELF. Then generate the snapshot from the linked ELF.

```sh
cargo run --offline --locked -p opendac-xtask -- player-size path/to/player --snapshot
```

## What the gates measure

- **Low RX.** The verifier subtracts the highest end address of an allocated low-RX section from the start of `.high_page`. This counts only contiguous trailing space available before the proof page. The minimum is 4,096 bytes for the 224 KiB player, preserving a full page for growth.
- **MSP and PSP.** The simulator samples both Core A SP banks after every executed instruction and exception entry, starting from Reset. It records the maximum downward displacement from each stack top, including reserved but unwritten frames and the IRQ frame on PSP. An out-of-range pointer fails the replay. The PSP reset value is ignored until startup initializes it. Both banks must show nonzero use and retain at least 256 bytes within their 4,096-byte MSP and 8,192-byte PSP reservations. The replay also checks the existing stack-floor canaries after playback.
- **Coverage.** The workload boots the linked player, navigates a modeled SD card, plays 96 kHz FLAC with IRQ DMA, pauses, resumes through EOF, stops another play with Back, reads the framebuffer over USB Control and restarts to EOF in the same boot. It validates the digital PCM and playback behavior along the way. The peaks apply to that simulator workload. USB DAC and File mode, other formats, fault paths and Core B's stack are outside this measurement. It provides no worst-case stack bound, physical timing or measured analog output.

## v0.4.0 baseline and v0.5.0 unified single binary

The historical v0.4.0 baseline used separate profiles at `63bb180`:

| Profile | RX bytes | Low RX free | Core A MSP peak | Core A PSP peak |
| --- | ---: | ---: | ---: | ---: |
| Virtual Nano (historical v0.4.0) | 155,648 | 60 | 112 / 4,096 | 3,712 / 8,192 |
| Hardware (historical v0.4.0) | 196,608 | 36,024 | 112 / 4,096 | 3,688 / 8,192 |

In v0.5.0, OpenDAC dropped the 152 KiB vs. 192 KiB split and unified all builds onto the single 192 KiB player binary for both emulator and Echo Nano HW 1.0.0. [Firmware size limits](../firmware/firmware-size.md#what-limits-rx-size) · [Player build recipe](../../xtask/src/player.rs)
