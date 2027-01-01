# Experimental mount index

> Historical v0.5.3 experiment. Its commands and symbol names apply to that tag only. v0.5.4 uses [one player memory layout](player-recipe.md#player-memory).

[v0.5.3](../../CHANGELOG.md#v053) shipped the [three-page cache](052-cache.md). The extra 20 KiB remains unallocated in the standard player. See [GitHub Issues](https://github.com/jgennari/OpenDAC/issues) for follow-up on cache performance and RAM ownership.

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

## Verification at 652b8b2

The host suite passed. The indexed build passed 231 board unit tests, 32 library player tests, 56 linked simulator cases, four private replays, three simulated crashes and USB handoff. A separate seeded simulator run changed 4,949 interior words and preserved both 256-byte guards through USB handoff. The linked FLAC navigation fixture crossed a page in 213.25 ms with no faults or underruns. The sustained 44.1 kHz FLAC replay matched all 10,243,548 source frames.

At this stage of development the standard build had yet to pass verification. Three verification attempts reached the Chromium audio test and reported 32, 11 and 33 destination underruns on the 30-second 96 kHz FLAC. Replaying the previously verified bundle at ad863ed on the same host produced 14 underruns. Both builds omit the index. The cause remains open. The earlier bundle stayed in place. Reproduce with `./scripts/nano-smoke.sh target/dist/web --release v0.5.3` for that baseline and rerun full verification before replacing it.

## Repeatable RAM checks

The [USB handoff test](../../sim/src/nano/session_tests.rs) seeds the entire interval before startup. It requires writes across most of the interior and checks both guards on entry to Music, USB File and USB DAC and after returning. Use the indexed ELF for this test. See the [warm restart test](053-qualification.md#warm-restart-with-retained-sram) for separate crash coverage.

```sh
NANO_RX="$(./scripts/player.sh path --mount-index)" \
  cargo test --offline --locked --release -p opendac-sim --lib -- --ignored linked_mount_index linked_music_usb_file linked_crash
```

## Browser playback follow-up

The [web compiler recipe](../../scripts/web.sh) enables whole-program link-time optimization with one code generation unit only for the WebAssembly build. The output dropped from 1,659,803 to 1,551,647 bytes on the test Mac. Firmware flags, playback timing, queue sizes and verification thresholds are unchanged.

Chromium 153 on the M1 Max completed the same WAV and 96 kHz FLAC smoke tests with zero output underruns and no queue gaps for both imported ELFs. Minimum FLAC reserve was 118.9 ms for the indexed trial and 140.5 ms for the standard player. The runs establish that both passed on this host. Host load varied between runs, so they cannot isolate a single cause of the earlier underruns.

The [v0.5.3 release workflow](https://github.com/jgennari/OpenDAC/actions/runs/51237782009) recorded three browser FLAC underruns on its first run. The same tagged code passed on retry with zero underruns and zero queue gaps. The cause of the intermittent failure remains open.
