
## Local v0.5.2 refresh

Home, Library card and list changes spanning more than one page use the other half of the OLED controller RAM. Write all four pages there, then switch the start line between 0 and 32 in one transaction. An interrupted write leaves the previous selection visible. Keep the last confirmed bank for sparse changes and hold previews. Staged transfers skip the inter-byte timer while retaining audio service. The simulator checks both directions and the bus test checks the actual packets. Confirm this mapping visually on HW 1.0.0 because USB mirrors the source framebuffer.

For other updates, compare four eight-row pages against the previous upright framebuffer and transfer only changed pages in physical order. A single changed band takes 139 bytes instead of 556. During playback the next byte becomes eligible after 125 µs, down from 1 ms. The scheduler still services audio between transfers. The nominal spacing excludes bus and audio work. It is not a measured panel frame rate. An interrupted hold preview forces a full repaint.

Run `cargo test -p opendac-board --features player --lib sparse_refresh` to compare all 16 page masks with full-frame traffic.

### Earlier single-buffer Virtual Nano timing

Run `cargo run --release -p opendac-sim --example album_walk -- IMAGE OUTPUT_DIR --timing` with each local player ELF. Use separate output directories. The same 16-second WAV plays throughout. The script reports guest milliseconds from input to the first sample matching the final target pixels in a roughly 917 ms window, sampled every 100,000 guest steps. It compares the volume band or all three list rows, excluding the moving header.

| Action during playback | v0.5.1 | Local v0.5.2 |
| --- | ---: | ---: |
| First volume step | 512 ms | 54 ms |
| Click to browse | 875 ms | 183 ms |
| Move selection one row | 595 ms | 212 ms |

These single-run results include time waiting for an in-flight transfer. Test continuous wheel motion and visible tearing on the actual panel before release.
