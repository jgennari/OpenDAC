# Grouped library paging

Artists groups tracks by album artist, falling back to artist and then Unknown Artist. Albums uses the pair of album title and that artist identity, including when opened directly from the Library. Missing album titles use Unknown Album. Group identity preserves case and the full text supplied by each tag reader. Display order folds ASCII case, then uses exact bytes to break ties. Albums with the same title sort by artist.

A library that fits in the compact track catalog can open groups directly. When it overflows, the standard player walks the card cooperatively to fill a window of distinct groups. Each window retains the lowest keys above its previous boundary that fit in 32 slots and the shared text pool. When a candidate cannot fit, the scanner can evict greater keys and reclaim unused label space. After the first overflow, the greatest retained key can only decrease. A duplicate therefore stays in the same window even when its files occur far apart on the card. The first file supplies the representative used when opening the group.

An uncached forward group window takes another card walk. A cold backward jump or Back to an evicted parent replays the necessary windows. The three-page listing cache serves eligible revisits, and the cutoff borrows the existing track-hint byte storage during group scans. Opening an album restores that storage to track hints. Directory and tag reads continue through the cooperative poll loop, with audio service callbacks during comparisons and text reclamation.

Run the host fixtures and check the linked image from the repository root.

```sh
cargo test --offline --locked -p opendac-board --lib --test library_player --features audio-engine-output-irq
./scripts/player.sh build
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$(./scripts/player.sh path)" --profile player
```

The fixtures cover reverse directory order, same-title albums with different owners, case-distinct names, duplicates beyond a window, text pool eviction, cold reverse paging, Back, and the one-sector-per-poll read limit. Physical SD latency and playback continuity remain to be measured.
