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

## Nano digital measurements

On 2026-12-25, a USB-powered HW 1.0.0 Nano with 813 tracks across 17 directories ran the v0.5.11 candidate from `3991e87`. All 18 distribution checks passed, including private checks. All 23 manifest hashes matched. Full readbacks of the primary and secondary matched the new candidate and the original secondary respectively.

The first implementation waited for Player entry to mount the card. From Home, Artists took 427 ms and Albums took 353 ms. Moving read-only preload to Home let the device prepare the library before the first navigation command.

Each row below used a separate Loader restart with USB still connected. The last health reading before each run showed 2.17 to 2.34 seconds of uptime. The host verified a complete 813-track index on Home, then sent Select, Rotate and Select back to back over USB Control. The timer stopped when the mirrored display returned the expected first-row pixels in chunk 5. A separate framebuffer capture confirmed all three rows.

| Cached view | From Home | From final Select |
| --- | ---: | ---: |
| Artists | 112 ms | 89 ms |
| Albums | 135 ms | 109 ms |
| Artists after manual rebuild | 143 ms | 71 ms |
| Albums after manual rebuild | 127 ms | 71 ms |

An additional run with explicit pauses between commands and variable USB latency took 317 ms from Home and 62 ms from final Select. The 250 ms target covers opening the cached view. These are host-observed samples, not guarantees for power-on, the initial scan, navigation before preload finishes or the physical display refresh.

One click on Rebuild Library showed Request Accepted. The index dropped from 813 tracks to 77 at the first sample, then completed with 813 tracks, 17 folders and zero skips. Rebooting preserved the result. Opening an album and briefly playing a 44.1 kHz track credited 163,680 frames. Stop reported phase 4 with no first fault, underflows, cleanup or renderer errors. No crash record was present. The device returned to Home. File mutations and interrupted writes were tested on synthetic cards only. No analog output was measured.
