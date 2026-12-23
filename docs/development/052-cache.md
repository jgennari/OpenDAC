# v0.5.2 Nano library cache

Files, Artists and Albums share three slots for recently visited pages. The player saves completed pages on navigation and replaces the least recently used slot when full. A hit restores the listing without a directory scan. Eviction, a remount or a browser reset can make the next visit cold. The card remains authoritative and the cache never writes to it.

- **Files** keeps eight directory entries per page with lookahead, the continuation position, selection and playback captions. A return to a cached directory uses its most recent page. Back beyond eight levels can still read the FAT parent link. Unfinished tag reads can continue after a listing hit.
- **Artists and Albums** reuse the resident catalog and cache completed scan windows when paging or changing groups. Each snapshot holds up to 32 records with playable keys and 800 bytes of shared text. Grouped artist and album listings can reuse the snapshot even when distinct tags look identical on screen. Track windows requiring duplicate hints or fallback performer names scan again to rebuild that metadata. Windows with more than 800 bytes of text also scan again. Moving beyond a restored window on a miss can require replaying the scan. Playback retains its own queue.
- **Memory** combines the former parent cache with 4,064 bytes of the 4 KiB scratch tail after the boot proof. The last 32 bytes remain reserved for diagnostics. The linker and media layout assertions protect the boundary. The [20 KiB candidate](mount-cache-memory.md) stays unused.

Idle polling can stage the first visible entry of the selected child folder or one extra entry beyond the existing forward page lookahead. It begins after 100 ms without a navigation input. The predicted read uses the shared FAT directory cursor and takes at most one directory step per poll. A completed result is keyed by directory cluster and page. Enter and forward paging consume only a matching result and continue from its saved position. Speculation leaves the visible page untouched and uses the same entry filter and folders-first insertion as demand reads.

Call `Folders::note_input_time(now, event)` before processing input and `Folders::set_poll_time(now)` before the idle `Folders::poll`, using the same monotonic microsecond clock. Continue to run playback and active-view work first. Playback browsing uses the existing foreground-only poll and storage arbitration. Back clears pending edge rows and page targets, and an abandoned catalog window restarts at the first window.

Run `cargo test -p opendac-board --test library_player` for the host fixture tests and `./scripts/player.sh build` with the media wiring for the linker and scratch bounds. The fixtures exercise read counts, cached Back, the quiet interval, forward page ordering and abandoned catalog windows.

## Local checks

Host fixtures counted zero extra listing reads on cached Back and child reopen, grouped artist navigation and adjacent album window revisits. A fourth listing evicted the oldest sibling and resetting the browser forced a fresh load. With audio running the player uses the parent cache but suppresses speculative reads. Active playback keeps the existing SD arbitration.

Run the following after installing the FLAC command-line encoder.

```sh
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --release -p opendac-sim --test nano_endurance flac_navigation_latency -- --ignored --exact --nocapture
```

On the three-slot build, Files retains the prior frame while the next page fills so that lookahead and a partial count cannot flash on screen. The 44.1 kHz FLAC simulator test checked all seven setup taps individually, then measured 221.50 ms across the page and 204.75 ms for the next row with 27,629 continuous stereo frames and zero faults and underruns. Both measurements include the simulated panel transfer and meet the 250 ms deadline.

Before the three-slot change, the linked simulator measured 189.00 ms to cross an eight-entry page and 114.25 ms for the following row during 48 kHz FLAC playback. It captured 22,205 continuous stereo frames with zero faults and underruns. The previous build measured 167.25 and 114.75 ms in this scenario. This single comparison showed a slower page crossing during playback. The cache benefit was measured separately by counting reads on Back. Neither check measures the physical panel or analog output.

Initialize the cache and edge with their own constants. Taking the fields from the entire empty browser can link a large unused copy into the 192 KiB firmware image.

The full-catalog WAV replay caught an audio interruption while opening a sorted list. Stable binary insertion bounds the 32-row rebuild to five comparisons per incoming record and preserves duplicate track order. The linked `browse_full_catalog_during_playback` test checks continuous output through Files, Artists, Albums and the return to the active file.

During playback the player retires any browser read in flight before feeding audio. On Now Playing it then skips the browser poll entirely. A sustained 44.1 kHz FLAC replay previously reported fault 23 at sample 1,990,560. Use `cargo test --release -p opendac-sim --test nano_sustained sustained_flac -- --ignored --exact --nocapture` with the linked ELF to check the entire stream.

## Folder track labels

Files lists the immediate subdirectories and visible WAV, FLAC and MP3 files on the card. Each eight-entry page shows folders first and preserves card order within each group. Opening an artist with loose files shows those tracks directly. A nested album appears only when it exists on the card. Artists and Albums still use the separate tag catalog.

Files keeps the FAT name, including its extension and any numbers or suffixes already on disk. Long names fit up to 96 UTF-8 bytes. The player collects a separate numbered caption for Now Playing as tags arrive. The queue captures up to 40 bytes at playback start, so starting immediately can still use the filename. MP3 indexing reads only the first sector.

Run `cargo test -p opendac-board --features player --test library_player` to check opaque filenames, mixed pages, cached Back and page boundaries. The linked Nano endurance tests cover tagged FLAC browsing and mixed-format playback.

## Protected Files parent

Entering a child links its cluster to the completed parent page, including its path, selected row and viewport focus. Before saving a child page, the player promotes that parent in the shared three-slot cache. Paging in a large child therefore keeps the immediate parent available for Back. Older ancestors and incomplete pages can still require SD reads. A surviving link also works beyond eight levels, where a miss uses the FAT parent link.

The 321-file host fixture walks all 41 pages, backs out to the second parent page without listing reads and reopens the last child page. The 30-level fixture checks that the immediate parent is ready before another poll after playback. Run the player library tests above to reproduce both.
