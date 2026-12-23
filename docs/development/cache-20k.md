# Nano navigation and the 20 KiB candidate

[Follow-up on the flashed build](cache-20k-handoff.md) covers Loader access and supersedes the preliminary capacity budget below.

**Decision for local v0.5.2 at 63626dc** — Protect the current parent first. Separate group labels from track playback hints. Pursue a mount-local index if the extra RAM passes hardware qualification. Leave the installed image and memory map unchanged during this spike.

## What made Back slow

On the Nano, reopening Gracie Abrams showed albums within a 600 ms sample. Back still showed READING SD after 1.8 seconds. Live screen samples cannot identify the precise reason for a cache miss.

[Compact::cacheable](../../board/src/library/player/compact.rs) rejects an entire snapshot for over 800 bytes of text, a missing performer reference or a duplicate requiring hints. [Grouped scans](../../board/src/library/player/folders.rs) can hold distinct tags that render identically. The UI suppresses hints for groups, yet the same rejection rule applies. Eviction and incomplete scans are other possible misses.

I measured host block-device reads on 724 synthetic WAV files, 17 artists, one album per artist. Each Back column below is the return from the first artist's albums. The second return gave identical counts.

| Artist labels | Cold Artists | First open | Back today | Group eligibility change | Group snapshot |
|---|---:|---:|---:|---:|---:|
| Short and distinct | 2,319 | 2,218 | 0 | 0 | 0 |
| Two differing only in case | 2,319 | 2,218 | 2,218 | 0 | 0 |
| 17 names of 50 bytes | 2,279 | 2,218 | 2,218 | 2,218 | 0 |

All three reopened the same artist with zero reads. These are sector calls on a fixture. The installed card may have different metadata and layout. The probes reproduce two mechanisms without diagnosing that specific card.

| Thumb build | Free before proof page | Above 4,096 B floor | Result |
|---|---:|---:|---|
| Installed baseline | 4,340 B | 244 B | Verified previously |
| Skip track-only hint checks for grouped artist and album rows | 4,300 B | 204 B | Layout passes |
| Store file keys, group offsets and 1,024 text bytes in a group variant | 3,928 B | −168 B | Reject |

Both experimental builds passed 27 host library tests including the probe. Neither is qualified for installation. The group variant fits the existing RAM slots but adds code. Additional data RAM cannot pay that code cost. Replace duplicated scan and restore paths before adding a full index. Keep the 192 KiB image, stack limits and proof page.

## Is 0x0300b000–0x03010000 available?

This half-open SYSRAM0 interval is exactly 20,480 bytes. The [linker](../../board/player.ld) puts the descending [emergency stack](../../board/src/bin/player/crash.rs) top at its lower bound. The [codec and USB workspace](../../src/nano_layout/mod.rs) starts at its upper bound. Neither boundary can move. Stock [input and settings](../hardware/board-map.md), [audio](../hardware/audio-sequence.md) and [USB overlays](../history/hybrid-usb.md) used addresses inside it. Those historical owners matter on handoff and reset.

The isolated simulator seeded the region with 0x6d before boot, rejected overlapping CPU accesses through the bus and DMA descriptor or sample accesses, then checked the pattern at teardown. The verified ELF was `0c792c6fdc74c9d404c3bcfd81c12721906c5520f4d6b50d06c0c4938f5beb05`. **59 tests passed with 76 intact teardown checks** including crash handling, warm restart, SD removal, playback, standby and USB transitions. This extends the [earlier post-input probe](mount-cache-memory.md). It covers modeled access paths only.

**Hardware decision remains open.** Start with a read-only diagnostic recording full-range checksums and boundary samples at handoff, after boot, on USB transitions and before reset. Changes while unowned are a stop condition. A stable checksum alone cannot rule out readers. Review live interrupt vectors, DMA destinations and remaining Loader dependencies. Only after that review use a private reversible test image, unloaded output and known rollback, testing guarded pages one at a time with address-dependent patterns and neighboring region checks for aliasing. Preserve any handoff state needed on reset. Exercise cold and warm boot, crash, standby, hot swap, USB File and Loader return. Require positive linker ownership, verifier bounds, stack and audio replay checks before production allocation. Do not run the simulator's blanket fill on hardware.

## Capacity from the music share

A read-only Mutagen scan of Saturn music counted 623 FLAC and 101 MP3 files in 12 track directories. First album artist, otherwise artist, gave 23 distinct strings and 59 artist/album pairs. The Nano displayed 17 artists. The desktop parser, grouping rules and card contents can differ. Counts use UTF-8 plus one byte per string. Artist names used 459 B, album names 1,117 B, titles including filename fallbacks 13,809 B and filenames 28,863 B. The largest album had 46 tracks. The largest directory had 321 files, or 41 eight-entry pages. There were 96 track pages before parent listings.

At 12 B per track, keys and ordering cost 8,688 B. With titles and group strings that reaches 24,073 B before offsets and bookkeeping. A full text cache cannot fit in 20 KiB at those widths. Keep names for visible track pages on demand.

### Proposed budget if qualified

| Extra bytes | Intended use |
|---:|---|
| 9,216 | 768 track references at 12 B each. Cluster and size, album ID, disc and track number. Fall back on unrepresentable values. |
| 2,048 | 64 artist and 128 album descriptors at 8 B each plus 512 B for counts, validity, order and work state |
| 3,072 | Shared variable-length UTF-8 group names |
| 3,072 | 96 FAT page checkpoints at 32 B each, including a 24 B cursor, directory cluster and page |
| 2,560 | Recently viewed title strings, keys and offsets |
| **20,480** | Design ceiling. Deduct hardware guards and measured alignment before freezing capacities. |

Keep the existing three slots separate. Reserve one for the immediate Files parent, use the others for nearby pages. Checkpoints allow resuming a cold page without walking the prefix. Fetching its entries still needs I/O. Group descriptors should resolve both Artists and Albums, including identically titled albums by different artists. Use stable track IDs, separate sort order and an independent playback queue. A mount generation scopes every key. Never truncate long labels to decide identity. Fall back to current scans on overflow, with partial coverage marked explicitly.

## Asynchronous behavior

1. Serve Back from the protected parent or completed group index immediately, including cursor and focus. Keep the previous framebuffer while a cold destination loads. Only publish a stable three-row window. Preserve selection by key and withhold totals until known.
2. Reuse the cooperative [playback and SD arbiter](../../board/src/bin/player/media/playback.rs). Finish an outstanding transfer, service audio, then issue at most one bounded directory or tag step. Prioritize the requested page, then adjacent pages, then filling the index. Start background work while idle. Keep speculation off during playback until measured deadlines permit it. Keep Now Playing's current no-browse behavior.
3. Replace queued work on wheel movement. Use the existing 100 ms quiet interval before prediction. Increment a request ID on Back or retargeting. Retire a late sector without publishing it. Increment the mount generation and invalidate all state on removal, remount, media error or USB ownership transfer. Recheck both IDs before committing. Never publish partial canceled data as complete.
4. Build groups in one pass using exact interned identities. Keep the active view stable during indexing. Refresh sorted groups on re-entry. On a cold request prioritize its required work without starting another competing full-card walk. A first scan and uncached title reads still cost time.

The [reproduction](cache-20k-probes.md) includes a policy model. On a 41-page forward walk followed by reverse traversal, a shared 3-slot LRU retained two reverse pages and lost the parent. Even 15 slots retained only 14 and lost the parent. Reserving one of three protected Back at the cost of one reverse hit. These are idealized page requests, excluding the live page and actual save timing. A separate unit-cost scheduling trace rejected stale completions after rapid turns and remount. A correct prediction removed one demand wait. Neither model predicts milliseconds.

**Next acceptance tests** — log cache rejection reasons and sector deltas on the actual card. Require zero listing reads on warm parent Back, first complete frame within one normal redraw, no stale publication after rapid changes, no reordered selection, no cross-mount reuse and no playback faults or underruns. Compare cold and warm median and p95 timings during idle and FLAC playback. Retain the existing 250 ms linked boundary deadline. Test many more artists, albums and tracks than the proposed caps.
