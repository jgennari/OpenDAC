# Read-only FAT32 for the board

[board/src/fat.rs](../board/src/fat.rs) mounts one volume over a mutable borrow of a `BlockDevice`. The device reports a count of 512-byte logical sectors and fills one sector per successful read. There is no write operation, allocator, global state or unsafe code. The same interface serves the SD model and synthetic disks.

## Reading a track

```rust
use echolab_board::{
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

Use `fs.read_dir("/")` for the root or pass a path such as `"MUSIC/LIVE"`. Call `next_entry()?` until it returns `None`. Entries are copied values in disk order, with a name, byte size, raw attributes and `is_dir()`. Drop the cursor before borrowing the volume again. Listing reads metadata only. Opening validates the selected object's chain, so a listing can include a file that fails to open.

- Paths start at the root with an optional leading slash. An empty directory path also selects the root. Empty interior components, trailing separators, dot traversal and backslashes are invalid. Lookup walks components iteratively and takes the first matching short name.
- Use ASCII 8.3 names without spaces, matched case insensitively. `ShortName` displays as uppercase dotted text. `as_bytes()` exposes the uppercase, space-padded 8+3 bytes. Long names are accessible through their supported aliases only.
- The cursor skips deleted slots, long-name records, volume labels, dot entries, reserved attribute bits and unsupported names. Hidden and system entries remain visible. A zero first byte ends the listing, even if more data follows.

## Geometry and bounds

Mount checks the sector signature and looks for a FAT32 boot sector at LBA zero or the first primary MBR entry of type `0x0B` or `0x0C`. A valid sector-zero volume with a plausible FAT32 partition entry is ambiguous and rejected. The selected partition must have a valid status, a nonzero start and length, and fit on the device. No extended partitions, GPT, FAT12/16 or exFAT.

The version-zero FAT32 BIOS parameter block must describe 512-byte sectors, power-of-two clusters of 1 through 128 sectors, reserved space and one or two FATs. The volume must fit inside its container. All FAT copies precede the data region. Mirrored volumes use the first copy, otherwise the active index must exist. Each FAT must cover two reserved entries and every complete data cluster. The data region needs at least 65,525 clusters and its last cluster number must be at most `0x0FFFFFEF`. Partial trailing clusters are inaccessible. Sector arithmetic uses 64-bit offsets, including the partition end.

Each link uses the low 28 bits of the FAT entry. Values from `0x0FFFFFF8` through `0x0FFFFFFF` end a chain. Free, reserved, bad and out-of-range links fail. Before returning a cursor or file, the reader walks its chain with a constant-space cycle check and a length bound.

- Directories can occupy up to 65,536 physical slots including skipped records. Enumeration is also bounded by the validated chain length.
- Nonempty files require exactly enough clusters to cover their 32-bit byte size, rounded up. Empty files require a zero first cluster. Extra preallocation and truncated chains fail. A cycle may hit the size bound before the cycle detector and report a length error.
- These checks are local to the accessed objects. They do not detect cross-linked objects, check duplicate names, compare mirrored FATs, inspect FSInfo, recover backup boot sectors or repair damage.

## Streaming and errors

`File` implements [wav::ReadAt](../board/src/wav.rs). Reads span sectors and fragmented clusters, stop at EOF, and leave the unused destination tail intact. Empty requests and offsets at or past EOF return zero. On error discard the destination because earlier sectors may already have been copied. A failed FAT transfer invalidates the cached sector before reuse.

The medium and contents must stay fixed for the mount lifetime. The device must report removal or replacement. Device errors propagate as `fat::Error::Device`, wrapped in `wav::Error::Source` during decoding. Retry only when the device still guarantees the same valid medium. If the SD model invalidates a card, drop its readers and volume, reinitialize the card and mount again.

The volume shares one 512-byte sector cache across FAT entries, directories and files. A cursor holds the volume exclusively. A failed read invalidates the cache before any retry. Budget separately for the device, WAV buffers and call stack. Opening walks the entire chain once, which can take time on a fragmented card. Forward reads resume from the current cluster. Seeking to an earlier cluster restarts at the first one. Adjacent reads in one sector reuse its data until a different sector is requested. The SD adapter checks media presence before serving cached bytes. Removal invalidates the card. The host must still latch media changes and drop the volume before replacement. No hardware latency or playback throughput has been measured.

## Offline checks

```sh
cargo test --offline --locked -p echolab-board --lib fat::
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
cargo clippy --offline --locked -p echolab-board --lib --tests -- -D warnings
cargo clippy --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi -- -D warnings
```

The tests use generated sectors only. They exercise both mount layouts, active FAT selection, directory filtering and limits, fragmented paths, random seeks, high LBAs, maximum file size, malformed geometry and links, cycles, and failed transfers. A generated 48 kHz stereo PCM16 WAV crosses nonadjacent clusters. Its test injects a read failure, retries and checks every sample.
