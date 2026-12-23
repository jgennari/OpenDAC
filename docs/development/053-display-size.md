# 0.5.3 display size

The player recovers 1,548 bytes of low RX space (1.51 KiB) against
`97e1398`. The reserved RX image remains 192 KiB because the high page
has a fixed address.

| Measurement | Baseline | Compact display |
| --- | ---: | ---: |
| `.text` | 162,482 B | 161,834 B |
| `.rodata` | 24,884 B | 23,984 B |
| Low RX end | `0x0307dff8` | `0x0307d9ec` |
| Gap before high page | 4,104 B | 5,652 B |

Typed icon IDs replace string matching in the renderer. The small icon
table stores one byte per row. The album card retains its 17-pixel disc
bitmap. The study fonts store the glyph width and scan lines in four
bytes for small glyphs and five for body glyphs. Packing happens at
compile time, using the original bitmap definitions. The clipped music
marquee decodes each scan line once before drawing its visible columns.

The icon change alone recovered 1,364 bytes. Font packing and the
scan-line traversal recovered another 184 bytes in the combined build.

From the repository root, use the same commands on both revisions.

```sh
./scripts/player.sh build
cargo run --offline --locked --quiet --target-dir target -p opendac-xtask -- \
  verify-memory "$(./scripts/player.sh path)" --profile player
cargo test --offline --locked -p opendac --lib ui
```

Both player builds passed offline memory verification. The host display
tests compare existing UI snapshots and a bitmap reference assembled from
the original icon rows, and check glyph widths and scan lines against
their source definitions. The reference frames matched pixel for pixel.
Panel timing and audio service deadlines require hardware measurements.
