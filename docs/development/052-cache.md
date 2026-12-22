# v0.5.2 folder browser cache

The browser keeps one completed parent page in scratch, including its full FAT entries, lookahead and directory position. Back restores its rows and selected item in the input handler without reading the card. A deeper visit can replace the cached parent. A cache miss uses the normal directory cursor, and a remount invalidates all cached results.

Idle polling can stage the first visible entry of the selected child folder or one extra entry beyond the existing forward page lookahead. It begins after 100 ms without a navigation input. The predicted read uses the shared FAT directory cursor and takes at most one directory step per poll. A completed result is keyed by directory cluster and page. Enter and forward paging consume only a matching result and continue from its saved position. Speculation leaves the visible page untouched and uses the same entry filter and folders-first insertion as demand reads.

Call `Folders::note_input_time(now, event)` before processing input and `Folders::set_poll_time(now)` before the idle `Folders::poll`, using the same monotonic microsecond clock. Continue to run playback and active-view work first. Playback browsing uses the existing foreground-only poll and storage arbitration. Back clears pending edge rows and page targets, and an abandoned catalog window restarts at the first window.

Run `cargo test -p opendac-board --test library_player` for the host fixture tests and `./scripts/player.sh build` with the media wiring for the linker and scratch bounds. The fixtures exercise read counts, cached Back, the quiet interval, forward page ordering and abandoned catalog windows.

## Local checks

The child-folder fixture returned to the completed parent with no extra card reads. With audio running the player uses the parent cache but suppresses speculative reads. Active playback keeps the existing SD arbitration.

Run the following after installing the FLAC command-line encoder.

```sh
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --release -p opendac-sim --test nano_endurance flac_navigation_latency -- --ignored --exact --nocapture
```

The linked simulator measured 189.00 ms to cross an eight-entry page and 114.25 ms for the following row during 48 kHz FLAC playback. It captured 22,205 continuous stereo frames with zero faults and underruns. The previous build measured 167.25 and 114.75 ms in this scenario. This single comparison showed a slower page crossing during playback. The cache benefit was measured separately by counting reads on Back. Neither check measures the physical panel or analog output.

Initialize the cache and edge with their own constants. Taking the fields from the entire empty browser can link a large unused copy into the 192 KiB firmware image.

The full-catalog WAV replay caught an audio interruption while opening a sorted list. Stable binary insertion bounds the 32-row rebuild to five comparisons per incoming record and preserves duplicate track order. The linked `browse_full_catalog_during_playback` test checks continuous output through Files, Artists, Albums and the return to the active file.

During playback the player retires any browser read in flight before feeding audio. On Now Playing it then skips the browser poll entirely. A sustained 44.1 kHz FLAC replay previously reported fault 23 at sample 1,990,560. Use `cargo test --release -p opendac-sim --test nano_sustained sustained_flac -- --ignored --exact --nocapture` with the linked ELF to check the entire stream.

## Folder album rows

On the Nano, entering a subdirectory whose first page contains FLAC or MP3 tracks and no folders opens an album list scoped to that directory. The scan follows the existing bounded traversal and groups by album within that scope. Tagged tracks show their number and title in the list and Now Playing. The card remains read-only. The root, ordinary WAV folders and mixed pages with directories keep the direct file browser. Unsupported or missing tags can still leave filename labels or Unknown Album.

The current directory stays in the folder page. Once the scoped scan completes, the same storage used for a parent page can hold one list of up to eight album names (96 UTF-8 bytes each) and their first track keys. Back from an album and reopening the same artist can reuse these rows. A different parent can replace them. Remount clears them. Larger lists and opening the track list require another scan. The global Artists and Albums cards keep separate catalog behavior.

Run `cargo test -p opendac-board --features player --test library_player artist_folder_caches` for an interleaved album fixture with opaque filenames. The test checks ordering, title and number on both screens, queue identity and read counts on Back and re-entry.
