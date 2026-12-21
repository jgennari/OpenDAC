# Music metadata index

The shared `echolab::metadata` module uses fixed-capacity storage and can run
without an allocator. The simulator and board choose their own capacities and
resolve path IDs to their own file handles. The library keeps its index across
browse visits and clears it when the library root or mounted volume changes.

## WAV INFO

The parser reads little-endian RIFF/WAVE containers and visits top-level
`LIST` chunks with type `INFO`, including lists after the audio payload. It
jumps over other payloads and observes each chunk's declared size and pad byte.
It checks container structure and leaves playback format validation to the
decoder.

| Field | Recognized INFO IDs |
| --- | --- |
| Title | `INAM` |
| Track artist | `IART` |
| Album | `IPRD` |
| Album artist | `IAAR`, `aART` |
| Disc | `IDIS`, `TPOS` |
| Track | `ITRK`, `IPRT`, `TRCK` |

Each scan visits at most 128 headers across top-level chunks and INFO entries.
A recognized value may occupy up to 128 bytes, including any NUL terminator.
Values use UTF-8 up to the first NUL, with surrounding whitespace trimmed.
Oversized, empty, invalid UTF-8 and control-containing values are skipped.
The first usable value wins. Disc and track accept positive integers up to
65,535, optionally followed by a slash and a positive total. RF64, RIFX,
legacy code pages and other metadata containers are outside this baseline.

`InfoReader::step` requests at most one read of up to 128 bytes and supports
short reads. The caller determines the work behind a read, including FAT
chain traversal and sector access. A source error can be retried. A structural
error or scan limit leaves the caller with filename fallback. Files without
INFO return empty tags. Internally, chunk offsets after the RIFF header are
relative to byte 8 and fit in 32 bits across the full RIFF size range.
The callback receives absolute file offsets as before. Header and padded
payload bounds are checked before reads are scheduled.

## Grouping and capacity

Artists lists the effective album artist, using the track artist when the
album artist is missing. A compilation with a common album artist stays
together and retains its per-track artists. Albums are identified by album
title and effective album artist. Missing fields display as Unknown Artist or
Unknown Album, and a missing title displays the supplied basename.

Albums sort by title then artist. Tracks in an album sort by disc, track,
title and path ID. Missing disc sorts with disc 1 and missing track follows
numbered tracks on that disc. All Tracks sorts by title and path ID. Text
ordering folds ASCII case and uses original UTF-8 bytes to break ties. Group
identity is case-sensitive. Playback can keep its order by copying the
selected view's path IDs into its own queue before the index changes.

`Index<TRACKS, TEXT_BYTES>` takes at most 65,535 slots and 65,535 text bytes.
Each distinct nonempty string consumes its UTF-8 length plus a two-byte
length prefix. A repeated string reuses its arena entry. A rejected insert
leaves the previous entries and orders intact. A name-heavy library may fill
the text arena before all slots are used. Folders can still browse the
filesystem because it has its own enumeration and path resolution.

The 64-slot reference configuration supports the tested library of 64 tracks
with 12-byte basenames, eight albums and four artists. It used 1,020 of 2,048
text bytes and rejected track 65. Platform limits depend on the configured
slot and text capacities and on any platform-owned path storage. `PathId`
can hold a unique volume-scoped locator or a hash of canonical path bytes.
Callers using the hash must resolve collisions against their stored paths.
A duplicate ID is rejected by the index. IDs are stored separately from
the smaller metadata records, saving four padding bytes per slot. An
insertion checks existing IDs and scans the arena for reused text, then
binary-searches and updates three sorted slot arrays. Ordering compares
the stored UTF-8 bytes directly and checks UTF-8 when returning public
strings. Duplicate checks, text scans and slot movement can still take
longer as the index fills.

## Offline measurements

Type sizes measured with Rust 1.96.0. Cortex-M3 sizes come from ELF symbols
compiled for `thumbv7m-none-eabi`. These figures exclude caller-owned
paths, filesystem caches, playback state and stack overhead.

| Type | arm64 macOS before → after | Cortex-M3 before → after |
| --- | ---: | ---: |
| `Index<32, 2048>` | 3,016 → 2,888 B | 3,016 → 2,888 B |
| `Index<64, 2048>` | 3,976 → 3,720 B | 3,976 → 3,720 B |
| `InfoReader` | 728 → 680 B | 720 → 680 B |
| `WaveInfo` | 524 → 524 B | 524 → 524 B |

Nine alternating before-and-after optimized runs on arm64 macOS gave a
median of 14.94 → 9.82 ms for 100 builds of the 64-track reference index
in reverse insertion order, including fixture formatting and sanity
checks. The median for 10,000 in-memory scans of a 4 KiB PCM payload
followed by three tags was 1.88 → 1.80 ms. The parse timing ranges
overlapped. The timed scans skip the PCM payload and perform no SD I/O.

```sh
cargo test --locked --offline -p echolab --release --lib \
  metadata::tests::reference_capacity_and_host_measurement -- --nocapture --test-threads=1
```

The 32-slot index and one in-flight reader together save 168 bytes on
Cortex-M3. The [player budget probe](../history/player-budget.md#cortex-m3-memory-and-library-capacity-5c)
links with the revised metadata types. A full firmware link and a combined
stack measurement must account for path storage, playback buffers, display
and Live before setting a Nano release limit.

## Repeat boots

The current index lives in RAM and does not write to the card. The host
measurement isolates parser and index work. Compare cold SD scans with cache
validation time on matching media before adding persistent storage. A future
cache would need a format version, a volume identity, file identity and
change checks, and bounded validation of counts, text and path references.
Keep it outside the card and fall back to the read-only scan for missing,
incompatible or stale data. Hardware scan time and combined RAM and stack
usage remain open.
