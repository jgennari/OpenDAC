
## Local v0.5.2 refresh

Compare four eight-row pages against the previous upright framebuffer and transfer only changed pages in physical order. A single changed band takes 139 bytes instead of 556. During playback the next byte becomes eligible after 125 µs, down from 1 ms. The scheduler still services audio between transfers. The nominal spacing excludes bus and audio work. It is not a measured panel frame rate. An interrupted hold preview forces a full repaint.

Run `cargo test -p opendac-board --features player --lib sparse_refresh` to compare all 16 page masks with full-frame traffic.
