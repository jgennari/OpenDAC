# Local v0.5.3 mount index

Use the private variant in the linked simulator. The [Nano qualification log](053-qualification.md) tracks physical checks separately. The ordinary distribution and both diagnostic builds omit the index.

```sh
./scripts/player.sh build --mount-index
./scripts/player.sh bench-check --mount-index
cargo test --offline --locked -p opendac-board --features mount-index --lib --test library_player
NANO_RX="$(./scripts/player.sh path --mount-index)" \
  cargo test --offline --locked --release -p opendac-sim --test nano_endurance -- --ignored
```

Mount a virtual SD card, enter Player and browse Files, Artists or Albums. Files keeps priority. The existing SD poll loop walks the card and parses tags in bounded steps. Playback suppresses background work. Explicit browsing can still request work. Back cancels a pending destination. A new mount clears both the catalog and the directory positions. No database is written to the card.

- **Artists and Albums** become available together after a complete scan. The first request can wait for that walk. Group names and track references remain in RAM. Track titles are fetched on demand from the selected album. A missing title or collision in an eight-bit fingerprint of displayed characters uses the directory scan for that album to retain filename and folder hints. A collision can cost time but cannot merge songs.
- **Files** keeps the three recent page slots and records up to 44 directory positions every two eight-entry pages. A miss resumes at the nearest earlier position in that directory. Old positions are replaced in insertion order. A checkpoint still needs SD reads.
- **Limits** are 768 tracks, 64 artists, 128 albums and 2,048 bytes of shared group names including terminators. An overflow, skipped entry or duplicate starting cluster abandons the build and returns to the existing paged scanner. The normal depth limit of the metadata scan still applies. Files retains its independent FAT navigation.

The [linker interval](053-layout.md) leaves at least 256 bytes untouched at either end. The indexed variant compiles MP3 synthesis for size, recovering 1,032 bytes on the initial trial. The revised image has 4,380 bytes before the reserved page, 284 above the minimum. Physical MP3 timing remains open.

In host fixtures, moving to item 54 of 60 in Artists or Albums and opening its album grouping required zero additional listing reads. The one-track WAV album needed two sector reads and Back needed zero. Cold reverse Files jumps in an 800-entry directory each took five reads. The tests check at most one sector per poll, cancellation, card replacement and fallback through 2,049 files. These are synthetic read counts. Hardware latency and audio deadlines need separate measurements.
