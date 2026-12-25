# First Artists and Albums open

The linked Virtual Nano test times a Select gesture until the OLED shows the expected first three rows. The fixture has 256 WAV files in reverse order with distinct artists and albums. Each measurement starts with a new Nano. The test samples every 200,000 simulated cycles and counts single-sector SD read commands. Timings include the modeled button and display.

| Time allowed for indexing after Rotate | v0.5.9 Artists | v0.5.9 Albums | v0.5.10 Artists | v0.5.10 Albums |
| --- | ---: | ---: | ---: | ---: |
| Immediate | 22.6 M | 26.8 M | 18.2 M | 18.2 M |
| 8 million cycles | 19.2 M | 23.2 M | 10.4 M | 10.4 M |
| 24 million cycles | 19.2 M | 23.2 M | 5.2 M | 5.2 M |

Values are millions of simulated cycles. For either view, remaining sector reads fell from 885 to 784 for immediate selection, 785 to 430 midway and 785 to zero after indexing. The new build took 786 total reads in each schedule including mounting. The test waits for Back to finish and verifies the old screen is gone before reopening. Reopening takes zero additional reads. These are simulator results only.

Run from the repository root with the local Rust toolchain and firmware build dependencies.

```sh
cargo test --offline --locked -p opendac-board --features player --test library_player idle_catalog -- --nocapture
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release -p opendac-sim --test nano_endurance first_group_load -- --ignored --nocapture
```

The host test compares the previous scanner and the [mount catalog](0510-core.md) on identical 70-track FAT32 fixtures. Both views dropped from 316 reads to zero after indexing. Other fixtures cover the one-sector poll limit, scrolling across pages, same-name albums, cancelling during a walk, card replacement and a long-title overflow where the last file must sort first.
