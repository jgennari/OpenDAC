# v0.5.1 library browser

The Nano browser displays three rows under a five-pixel parent heading. A nine-pixel focus band inverts the row's existing pixels, including its icon and title. The position counts through SD folder pages and displays a denominator once the final page is known. Estimates are omitted for catalog windows whose overall row count is unknown. The three-row layout gives up one neighbor to keep the parent and playback progress on screen.

The renderer takes four label slots for compatibility and reads the first three for browsing. The selected name uses the existing marquee. Now Playing receives the queue title independently of the browse window. The firmware compares physical track identities for the active marker, which appears in the heading when the active track is outside the viewport. Progress redraws follow the 128-pixel strip and use the same output clock as Now Playing.

Folder pages still hold eight entries. The catalog still uses windows bounded by its record and string pools. The browser retains two UTF-8-safe, 40-byte labels and their identities at a crossed boundary. Scans remain incremental, with audio service callbacks during catalog work and drawing. The queue keeps its original source and cursor independently of the visible window.

On the Nano, Folders opens the sole SD source directly, and Back returns to Library. With a queue, Play from the browser, Back at Library root and selecting the active track return to Now Playing. Selecting a different track replaces the queue.

Run `cargo test -p opendac --lib` for UI tests and `cargo test -p opendac-board --test library_player` for folder and catalog crossings. The linked player can be checked with `./scripts/player.sh build`. Physical legibility and listener timing remain unmeasured.
