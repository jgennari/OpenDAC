# FAT32 for the board

[board/src/fat.rs](../../board/src/fat.rs) mounts one volume over a `BlockDevice`. The device reports a count of 512-byte logical sectors and fills one sector per successful read. Music browsing uses read-only operations. The player also supports [limited allocation and writes for the SD catalog](../development/0511-fat.md). The same interface serves the SD model and synthetic disks.

Firmware can store `OwnedFat32<D>` next to its directory and file cursors. `OwnedFat32::mount(device)` moves the device into the volume, and `volume.into_device()` returns it after unmounting. Use `OwnedFat32::try_mount(device)` to recover the device with the error on a failed mount. A recovered device may need reinitialization after a transport error. `Fat32<'a, D>` aliases `OwnedFat32<&'a mut D>` and retains the existing borrowed mount API.

## Reading a track

```rust
use opendac_board::{
    fat::{self, BlockDevice, Fat32},
    wav::{self, WavReader},
};

fn first_frame<D: BlockDevice>(
    disk: &mut D,
) -> Result<Option<[i16; 2]>, wav::Error<fat::Error<D::Error>>> {
    let mut fs = Fat32::mount(disk).map_err(wav::Error::Source)?;
    let mut file = fs.open("/MUSIC/TRACK~1.WAV").map_err(wav::Error::Source)?;
    let mut reader = WavReader::open(&mut file)?;
    let mut frame = [[0; 2]];
    Ok((reader.read_frames(&mut frame)? == 1).then_some(frame[0]))
}
```

## Scheduling a browser

Create a detached cursor with `fs.root_cursor()` or `fs.directory_cursor(entry)`. A call to `fs.poll_dir(&mut cursor)` returns an entry, `Pending`, or `End`. Keep the cursor across ticks and page boundaries. A poll processes at most one sector of slots or one FAT link and calls `read_sector` at most once. `Pending` also covers batches of skipped entries. The cursor reads the requested directory in disk order, so the first page does not depend on the size of its FAT chain or on unrelated directories. Cache pages and selection in the browser. The cursor does not retain previous pages.

Select folders and tracks by copying their `Entry`. `Entry::name` remains the uppercase, ASCII 8.3 alias. Formatting an entry prefers its validated VFAT long name, with an alias fallback. `Entry::long_name()` holds up to 96 UTF-8 bytes at a character boundary. `DirectoryCursor::long_name()` exposes the full name of the last yielded entry until the next poll. The parser checks sequence, checksum, record type, cluster field, UTF-16 and padding across sector and cluster boundaries. It supports up to 255 UTF-16 units. Deleted slots, dot entries, volume labels, reserved attribute bits and unsupported aliases are skipped. OEM-encoded aliases are outside the supported subset. Hidden and system entries remain visible. A zero first byte ends the listing.

`fs.file_cursor(entry)` prepares a selected file without a lookup or I/O. `fs.poll_file(&mut cursor, offset, dst)` returns `FileStep::Pending` after a FAT step or `FileStep::Read(n)` after copying a prefix within one sector. After `Pending`, poll with the same requested offset. A poll calls `read_sector` at most once, so the scheduler can alternate file and directory work on the same mount. `fs.bind_file(&mut cursor)` adapts the cursor to synchronous `wav::ReadAt` for a scoped operation. The adapter may walk multiple links per call. Use the polling API for bounded tag and header operations, especially when chunk offsets jump.

The compatibility interfaces `fs.read_dir(path)` and `fs.open(path)` eagerly check each accessed chain for diagnostics. `Directory::next_entry()` finds the next entry synchronously. The path APIs accept ASCII 8.3 aliases, matched case insensitively, with an optional leading slash. Both `""` and `"/"` select the root for listing. Empty interior components, trailing separators, dot traversal and backslashes are invalid.

## Geometry and bounds

Mount checks the sector signature and looks for a FAT32 boot sector at LBA zero or the first primary MBR entry of type `0x0B` or `0x0C`. A valid sector-zero volume with a plausible FAT32 partition entry is ambiguous and rejected. The selected partition must have a valid status, a nonzero start and length, and fit on the device. No extended partitions, GPT, FAT12/16 or exFAT.

The version-zero FAT32 BIOS parameter block must describe 512-byte sectors, power-of-two clusters of 1 through 128 sectors, reserved space and one or two FATs. The volume must fit inside its container. All FAT copies precede the data region. Mirrored volumes use the first copy, otherwise the active index must exist. Each FAT must cover two reserved entries and every complete data cluster. The data region needs at least 65,525 clusters and its last cluster number must be at most `0x0FFFFFEF`. Partial trailing clusters are inaccessible. Sector arithmetic uses 64-bit offsets, including the partition end.

Each link uses the low 28 bits of the FAT entry. Values from `0x0FFFFFF8` through `0x0FFFFFFF` end a chain. Free, reserved, bad and out-of-range links fail. Directory scans are limited to 65,536 physical slots including skipped records. The resumable cursor advances a second cursor two links per cluster transition to detect cycles, including cycles that begin after the head, before publishing entries from a repeated cluster. It can publish a valid prefix before reporting corruption. Discard the affected results on a structural error. A zero end slot stops the listing. The compatibility iterator checks the whole chain before publishing any entries.

Nonempty files require exactly enough clusters to cover the 32-bit byte size. Empty files require a zero first cluster. The detached file cursor checks the first link before returning data, then advances a fast cursor ahead of the read position until it verifies the expected end. Floyd's cycle check prevents returning bytes from a repeated cluster. Structural errors later in the chain can still occur after valid prefix bytes have been returned. A caller that stops reading early may leave later links unchecked. The eager file open verifies all links up front and rejects truncation, overlong chains and cycles before exposing data.

These checks are local to the accessed objects. Cross-link detection, duplicate names, mirrored FAT comparison, FSInfo, backup boot-sector recovery and repair are outside this reader's scope.

## Streaming and errors

The medium and contents must stay fixed for the mount lifetime. `BlockDevice` must report removal or replacement, including replacement with another card of the same capacity. Call `fs.check_media()` when displaying cached pages without polling either cursor. Device errors propagate as `fat::Error::Device`, wrapped in `wav::Error::Source` during decoding. Retry only when the device still guarantees the same valid medium. Entries and detached cursors carry no mount identity, so the caller must discard them together with cached pages and the mount after a media change. Mount the reinitialized card and start new cursors.

The volume shares one 512-byte sector cache across directory slots, file data and FAT links. A failed transfer invalidates it. Forward file reads resume from the current cluster. Backward seeks to earlier clusters restart at the head. Scanning and streaming can coexist through the detached APIs, though each physical sector read can still block for the device's full latency. The fast cursor adds FAT reads during sequential playback, particularly when fragmentation defeats the sector cache. The application must measure the refill margin before scheduling background reads during playback.

## Offline checks

```sh
cargo test --offline --locked -p opendac-board --lib fat::
cargo test --offline --locked --release -p opendac-board --test fat_library -- --nocapture --test-threads=1
cargo check --offline --locked -p opendac-board --lib --target thumbv7m-none-eabi
cargo clippy --offline --locked -p opendac-board --lib --tests -- -D warnings
cargo clippy --offline --locked -p opendac-board --lib --target thumbv7m-none-eabi -- -D warnings
```

The generated sectors exercise both mount layouts, active FAT selection, directory filtering and limits, UTF-16 names across fragmented clusters, malformed LFN fallback, long-name truncation, fragmented paths, random seeks, high LBAs, maximum file size, malformed geometry and links, cycles, removal and failed transfers. A fragmented 48 kHz stereo PCM16 WAV test injects a read failure, retries and checks every sample.

## Synthetic performance

The optimized host test in [board/tests/fat_library.rs](../../board/tests/fat_library.rs) generates sparse FAT32 sectors in memory. The selected 8 MiB WAV spans 16,384 one-sector clusters and the FAT links jump across sectors. The large directory contains 4,096 entries across 256 nonadjacent clusters. The table reports one single-threaded run. Read counts are deterministic for this fixture. Timings include synthetic sector generation and test assertions and vary by host.

| Operation | 16 entries | 4,096 entries |
|---|---:|---:|
| Cold mount to first selectable entry | 30.1 µs, 2 reads | 18.2 µs, 2 reads |
| Cold mount to end of directory | 0.32 ms, 3 reads | 7.58 ms, 768 reads |
| Selected entry to first decoded PCM frame | 1.83 µs, 2 reads | 2.08 µs, 2 reads |
| Cold mounted volume to first frame using eager path open | 14.11 ms, 16,387 reads | 13.63 ms, 16,642 reads |

The first 16 entries fit in one sector. Starting playback from the first selected entry takes two reads in both libraries, one FAT sector and one data sector. This test starts the selected file while the enumeration cursor is still on the first entry. Sequential polling of one byte in each of the 16,384 fragmented file sectors took 11.47 ms and 49,086 reads, including FAT lookahead. The test checks the one-read budget per poll under both sequential and interleaved access.

On the benchmark host, `Entry` is 120 bytes, `DirectoryCursor` is 1,328 bytes and `FileCursor` is 32 bytes. These sizes cover the individual types. A browser retaining cursors for nested folders, cached pages and an index must budget those copies separately.

The benchmark measures a directory and first decoded PCM in the host model. Nested lookup and removal have functional tests. Nano cold boot, repeat entry, changed-card and deep-library timings, worst input and Stop latency, SD transfer time, underruns, peak RAM and comparison with stock still require target measurements.
