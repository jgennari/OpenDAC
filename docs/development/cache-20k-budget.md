# Host model for the 20 KiB cache

The [Saturn survey](cache-20k.md#capacity-from-the-music-share) found 724 tracks, 23 artists, 59 artist and album pairs, 1,576 bytes of group strings and 96 track pages. The largest directory had 321 tracks. The model uses those aggregate counts and a synthetic directory distribution that matches them.

The [FAT file key and resume position](../../board/src/fat.rs) supply the field widths. The 24-byte position includes the optional hare cluster and its discriminant. A checkpoint adds a directory cluster and a Files page number with padding, for 32 bytes. Capture it immediately after the previous page’s last accepted row, before consuming lookahead. Page zero uses the directory start. The model assumes one disk-order listing and filter per directory. Grouped sort orders cannot use these positions.

A proposed 16-byte track row holds a file key, album ID, full [16-bit disc and track values](../../src/metadata/mod.rs) and two presence bits. Stable IDs are row indices. One track order holds 16-bit IDs sorted by album and then track order. Separate 16-bit artist and album orders hold group IDs. Each eight-byte group descriptor holds four 16-bit fields for a name offset, artist owner, and track range start and count. Artist rows use only the name offset. To open an artist, filter the album order by owner. Album identity uses the artist ID and the complete album name. Store complete UTF-8 strings, including a terminator. Keep the existing playback queue separate. Each additional full track order costs 1,536 bytes at the proposed cap and exceeds the remaining space even with an empty checkpoint table.

The layout reserves 256 bytes at each boundary and 256 more for mount generation, counts, validity and scratch. These are planning allowances. Use mount-wide invalidation for both tables on removal, remount, media error or ownership transfer. If counts, exact identity, text or field widths cannot be represented, leave catalog coverage incomplete and use the existing scan. Checkpoints can still cover a directory whose tracks do not fit the catalog.

## Recommended layout for Saturn

A read-only walk of the Saturn music share on December 22 found 12 direct subdirectories with 724 non-hidden WAV, FLAC and MP3 files in total. Including the Music root gives 98 pages. These are share counts. The physical card may differ.

| Save a cursor every | Positions required | Bytes including catalog and guards | Most accepted rows to skip on a covered page |
|---|---:|---:|---:|
| Page | 85 | 21,792 | 0 |
| Two pages | 39 | 20,320 | 8 |
| Three pages | 24 | 19,840 | 16 |
| Four pages | 18 | 19,648 | 24 |

**Start every two pages** and retain five spare positions. For growth, thin an existing stride-two table to every fourth page by keeping even-numbered checkpoints in sequence within each directory. Preserve the previous complete table until the new coverage is valid. The table below tests fixed strides independently. Dynamic thinning remains a proposal. Page zero always uses the directory start. Capture the cursor after the last accepted entry on the preceding page, before the next long-name sequence. The current Files `after_next` position already consumed lookahead and requires the saved entry to resume correctly.

## Run the model

From the repository root, pipe the Python fence to Python 3.

```sh
awk '/^```python$/{code=1;next} /^```$/{if(code)exit} code' docs/development/cache-20k-budget.md | python3 -
```

```python
from struct import Struct

TOTAL = 20 * 1024
GUARD = 256
PAGE = 8
TRACK_CAP, ARTIST_CAP, ALBUM_CAP, GROUP_TEXT = 768, 64, 128, 2048

ID = Struct("<H")
TRACK = Struct("<IIHHHBx")
GROUP = Struct("<HHHH")
POSITION = Struct("<IIIIIHBx")
CHECKPOINT = Struct("<24sIH2x")
assert (TRACK.size, POSITION.size, CHECKPOINT.size) == (16, 24, 32)


def align(offset, boundary):
    return (offset + boundary - 1) // boundary * boundary


def layout(checkpoints):
    sections = (
        ("state and scratch", 256, 4),
        ("track rows", TRACK_CAP * TRACK.size, 4),
        ("track order", TRACK_CAP * ID.size, 2),
        ("group descriptors", (ARTIST_CAP + ALBUM_CAP) * GROUP.size, 2),
        ("group orders", (ARTIST_CAP + ALBUM_CAP) * ID.size, 2),
        ("group strings", GROUP_TEXT, 1),
        ("recent title cache with keys and offsets", 512, 4),
        ("checkpoints", checkpoints * CHECKPOINT.size, 4),
    )
    offset = GUARD
    for _, size, boundary in sections:
        offset = align(offset, boundary) + size
    return align(offset, 4) + GUARD


def catalog_fits(tracks, artists, albums, text_bytes):
    return all(0 <= used <= cap for used, cap in zip(
        (tracks, artists, albums, text_bytes),
        (TRACK_CAP, ARTIST_CAP, ALBUM_CAP, GROUP_TEXT),
    ))


def pages(rows):
    return (rows + PAGE - 1) // PAGE


def checkpoint_pages(rows, stride):
    return range(stride, pages(rows), stride)


def populate(directories, stride, capacity, generation=1):
    # Each directory is admitted atomically after a complete scan.
    saved = {}
    for directory, rows in directories:
        positions = checkpoint_pages(rows, stride)
        if pages(rows) <= 65536 and len(positions) <= capacity:
            saved[generation, directory] = tuple(positions)
            capacity -= len(positions)
    return saved


def worst_replay(directories, saved, generation=1):
    worst = 0
    for directory, rows in directories:
        source = range(rows)
        positions = iter(saved.get((generation, directory), ()))
        cursor, next_page = 0, next(positions, None)
        for page in range(pages(rows)):
            if page == next_page:
                cursor = page * PAGE
                next_page = next(positions, None)
            start = page * PAGE
            stream = iter(source[cursor:])
            skipped = sum(1 for _ in zip(range(start - cursor), stream))
            visible = tuple(row for _, row in zip(range(PAGE), stream))
            assert visible == tuple(source[start:start + PAGE])
            worst = max(worst, skipped)
    return worst


def compare(label, counts, expected):
    directories = tuple(enumerate(counts))
    for stride, (wanted, kept, worst) in zip((1, 4), expected):
        saved = populate(directories, stride, slots)
        result = (
            sum(len(checkpoint_pages(n, stride)) for n in counts),
            sum(map(len, saved.values())),
            worst_replay(directories, saved),
        )
        assert result == (wanted, kept, worst), (label, stride, result)
        print(label, stride, *result)


slots = (TOTAL - layout(0)) // CHECKPOINT.size
assert slots == 44 and layout(slots) == TOTAL < layout(slots + 1)
assert layout(0) + TRACK_CAP * ID.size > TOTAL
assert TRACK.unpack(TRACK.pack(2, 0xffffffff, 127, 0xffff, 0, 3)) == (
    2, 0xffffffff, 127, 0xffff, 0, 3
)
assert catalog_fits(623 + 101, 23, 59, 459 + 1117)
assert not catalog_fits(724, 23, 59, 459 + 1117 + 13809)
assert not catalog_fits(769, 23, 59, 1576)
assert not catalog_fits(724, 65, 59, 1576)
assert not catalog_fits(724, 23, 129, 1576)
assert len(checkpoint_pages(8 * 65536 + 1, 4)) > 0
assert not populate(((0, 8 * 65536 + 1),), 4, 65536)
largest = ((2, 321),)
dense = populate(largest, 1, slots)
assert worst_replay(largest, {}) == 320
assert worst_replay(largest, dense, generation=2) == 320
assert worst_replay(((3, 321),), dense) == 320

saturn = (321,) + (37,) * 7 + (36,) * 4
assert (sum(saturn), len(saturn), sum(map(pages, saturn))) == (724, 12, 96)
# Dec 22 read-only Saturn directory walk. Include the 12-row Music root.
actual = (321, 80, 78, 54, 44, 35, 33, 24, 19, 16, 10, 10, 12)
assert sum(actual[:-1]) == 724
for stride, needed, skipped in [(2, 39, 8), (3, 24, 16), (4, 18, 24)]:
    directories = tuple(enumerate(actual))
    saved = populate(directories, stride, slots)
    assert sum(map(len, saved.values())) == needed
    assert worst_replay(directories, saved) == skipped
    print("Saturn including root", stride, needed, skipped, layout(needed))
assert sum(len(checkpoint_pages(n, 1)) for n in actual) == 85
print("bytes before checkpoints", layout(0), "slots", slots)
print("fixture stride requested retained worst_prefix_rows")
compare("321 tracks", (321,), ((40, 40, 0), (10, 10, 24)))
compare("Saturn shape", saturn, ((84, 44, 32), (21, 21, 24)))
compare("1025 tracks", (1025,), ((128, 0, 1024), (32, 32, 24)))
compare("4097 tracks", (4097,), ((512, 0, 4096), (128, 0, 4096)))
```

The fixed layout uses 19,072 bytes before checkpoints, including guards. Dense Saturn coverage needs 84 positions after excluding page zero in each directory, bringing the total to 21,760 bytes. Sparse coverage at stride four needs at most `(96 − 12) // 4 = 21` positions across any distribution matching the survey totals, bringing the total to 19,744 bytes with 736 bytes left.

| Fixture | Dense positions kept / needed | Dense worst prefix rows | Sparse positions kept / needed | Sparse worst prefix rows |
|---|---:|---:|---:|---:|
| 321 tracks | 40 / 40 | 0 | 10 / 10 | 24 |
| Synthetic Saturn shape | 44 / 84 | 32 | 21 / 21 | 24 |
| 1,025 tracks | 0 / 128 | 1,024 | 32 / 32 | 24 |
| 4,097 tracks | 0 / 512 | 4,096 | 0 / 128 | 4,096 |

The model visits every valid page from its closest saved predecessor and counts skipped accepted rows. It excludes the requested page, FAT slot filtering, long names, sector I/O and tag reads. A cold, unadmitted or invalidated directory starts from page zero. A directory beyond the 16-bit Files page range goes through the existing scan and its limits. Admission follows scan order, which matters when the table fills. The simulated replay counts do not establish latency or hardware availability.
