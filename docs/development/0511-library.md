# Persistent SD library for v0.5.11

Open Player with a writable FAT32 SD card. The first scan builds the [RAM catalog](0510-core.md) and creates a hidden, contiguous 128 KiB file named `OPENDAC.IDX` in the root. Keep the card inserted and the device powered while the file is created. The player never uses internal storage for this cache. Files still opens folders directly.

Once Home has been up for half a second with Player highlighted, the Nano can mount the card and preload an existing cache. This path only reads the card. Initial indexing, repairs and writes wait for Player or a rebuild request. Selecting Player earlier takes the regular mount path.

On later mounts, the player checks the [SD CID](0511-sd.md), FAT volume serial, format version, checksum, references and sort order before displaying cached Artists and Albums. It reads only occupied sectors from the [snapshot](0511-codec.md). The 128 KiB RAM budget, 45 KiB text budget and existing limits remain unchanged.

The background walker compares each file's start cluster and size with its cached record. A 32-bit fingerprint covers the ancestor names and clusters, file alias and long name, cluster and FAT modification date and time. Verification reads directory entries without opening unchanged tracks. Cached playback waits for verification and rejects absent or changed entries. An open grouped view stays stable. After returning to Library with playback stopped, the player removes missing and changed records, compacts labels, reads metadata for new or changed files and saves the result. A card with unchanged supported tracks needs no rewrite.

**Settings → Rebuild Library** queues a fresh scan with one click. Request Accepted acknowledges the request. If necessary, stop playback and open Player with the SD card inserted. Use this after editing tags with a tool that preserves size and timestamps. FAT timestamp granularity and fingerprint collisions can hide changes. A reboot before a queued rebuild starts loses the request.

## Failure handling

An invalid snapshot triggers a fresh scan. Oversized libraries retain paged browsing. On unsupported layouts, write protection, insufficient contiguous space or a conflicting root file, the player can operate without persistent updates. See [allocation requirements and interrupted-write risks](0511-fat.md). Cache load and save use bounded synchronous I/O outside playback. A device I/O failure can require a remount. Neither the checksum nor the card ID authenticates untrusted media.

## Verification

Run these commands from the repository root.

```sh
cargo test --offline --locked -p opendac-board --features player --lib --test library_player --test fat_cache
cargo test --offline --locked -p opendac --lib settings
./scripts/check.sh
./scripts/build-dist.sh --verify --version v0.5.11
```

The 813-track host fixture requires first-page results before verification finishes, no audio metadata reads and no writes on a subsequent unchanged mount. Other tests cover manual rebuilding, new files, timestamp changes, renames, moves, deleted representatives, stale playback, corrupt snapshots, card and volume mismatches, mirrored FATs and failed writes. The virtual Nano advertises write protection on its synthetic read-only SD card. Hardware timing requires a separate run using the [bench procedure](../deploy.md).
