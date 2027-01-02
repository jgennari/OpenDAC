# First Artists and Albums open

The linked Virtual Nano test times a Select gesture until the OLED shows the expected first three rows. The fixture has 256 WAV files in reverse order with distinct artists and albums. Each measurement starts with a new Nano. The original test sampled every 200,000 simulated cycles and counted single-sector SD read commands. For v1.0.1 the test samples every 20,000 cycles to resolve completion just below the unchanged 21 million cycle limit. Immediate selection took 20.82 million simulated cycles for both views. Reopening either view required no additional reads. Timings include the modeled button and display.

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

## Nano HW 1.0.0 digital check

On 2026-12-24 the local USB-powered Nano ran the verified v0.5.10 candidate from commit `686577e`. Full 11 MiB readbacks matched the previous v0.5.9 candidate before installation and the new primary afterward. The secondary matched the original 1.6.0 backup both times.

The host sent Select via OpenDAC Live and timed the first changed 32-byte chunk in the list area (chunk 5). A subsequent framebuffer capture confirmed the expected rows. Single samples include USB polling latency and do not measure physical OLED refresh.

| First open after waiting at Library | v0.5.9 | v0.5.10 |
| --- | ---: | ---: |
| Artists | 7,626 ms | 61 ms |
| Albums | 7,637 ms | 62 ms |

On v0.5.10 the host observed completion 4.96 seconds after entering Player with 813 tracks, 17 folders and zero skips. Reopening Artists took 51 ms. The test also crossed the 32-album page boundary, entered an album and returned to the selected row, browsed albums under an artist and opened the SD root via Files.

After a Loader reset the catalog started empty. Selecting Artists while only 53 tracks were indexed took 6.54 seconds with continuous display polling. After Back the catalog again reported 813 tracks and Albums took 35 ms. No crash record was present. The unit returned to Home. This test covered digital browsing only. Physical playback under load, battery behavior, card replacement and analog output remain unqualified.
