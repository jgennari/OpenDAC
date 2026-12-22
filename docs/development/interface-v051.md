# v0.5.1 interface plan

The [study](https://opendac-nano-study-jg-821.joeygennari.chatgpt.site/) is a silent prototype. Use the [v0.5.0 frames and controls](../simulator/interface.md) as the comparison set. Keep Home’s four destinations and the existing playback engine. The sample metadata, counts and levels in the study are illustrative.

## 1. Render with the current four-row fetch first

- Adapt the study’s 7-pixel title and 5-pixel caption glyphs in [the renderer](../../src/ui/display.rs). Test cleared and set pixels under inversion at 128 × 32. Distinguish folders, artists, albums and tracks. Use consistent card titles, right-aligned pagers and an open arrow only where available.
- Fold common accents, use a filename fallback and mark missing glyphs. Preserve [duplicate hints](music.md#duplicate-titles) and distinguish names that collapse after folding. Show LIVE versus DEMO on the first frame. After 1.1 seconds pan the focused title once, restore the compact label and reset on input.
- Match the playback marker by source and track using a valid active index. Never mark the same slot in another folder. Drive the header playhead from Now Playing time, redrawing for progress only on pixel changes. Preserve audio service callbacks.
- Keep the title above artist or folder. Place format between the clocks and retain unknown duration as `--:--`. Replace only the second line for 1.2 seconds after a volume turn. Mark the configured cap on an absolute scale, show MAX at the cap and MUTE at zero. Lowering the limit clamps live volume.

## 2. Change the viewport and label provider together

Pair [player media integration](../../board/src/bin/player/media.rs) with [music state](../../src/ui/music.rs). Replace aligned four-label reads with a bounded sliding range. Fetch the Now Playing title independently. Retain adjacent labels within the memory budget and test forward and reverse crossings of eight-entry folder pages and variable catalog windows, including short final pages.

Prefer three rows with a five-pixel parent heading and a nine-pixel inverted band. Show totals only when known. Compare with four dense rows before choosing one layout. Skip the SD picker when it is the sole source and make Back reverse that shortcut.

Click to browse. Play anywhere in the browser or selecting the active track returns without seeking or resuming. Selecting another track replaces the queue. With a queue, Back at Library root returns to playback. Stop returns to the track’s source. Manual skips wrap and preserve pause. Automatic advance stops at the end and leaves a displaced browser cursor alone.

## 3. Route input and recovery

- Expose debounced press, release and turn cancellation from [controls](../../board/src/controls.rs). Preview the contextual action with a stepped strip at 220 ms. Test release at 219, 220 and 549 ms as a click, 550 ms as one hold, and a turn during the press as cancellation. Preserve the separate power hold.
- Keep Always On and 15/30/60-second timeouts. Suspend drawing while asleep. Play wakes and pauses running audio even in the browser. Other inputs wake only, as does Play when paused or silent. Preserve the running Bench Test exception.
- Show wait during reads, insert then click for missing media, retry only when supported, Back for an empty folder and the known limit for capacity failures. Removal stops output and clears the queue. After remount reopen the source and require a fresh selection. Test with reordered files. Keep the failed title and offer skip or exit on decode error.
- Label wheel frequency and rocker volume on Sine Tone. Show host eject followed by wheel hold in USB File without claiming eject detection. Keep existing session ownership and require explicit restart after errors. Leave new mode shortcuts and wider tool redesign out of this patch.

## 4. Acceptance and evidence

- **Usability.** Ask a new listener to find an album and play a track in both layouts. Compare wrong turns and time to first audio with v0.5.0. Check recognition of the active track under a different focus and version suffixes before scrolling. Record the layout decision.
- **Host and simulator.** Add frame and event regressions for the cases above. Replay browsing, pause, skip, EOF and remount on desktop and Chromium under decode and SD load. Require no missed scripted inputs, accidental starts or audio underruns. Compare linked size and RAM with v0.5.0. Run `./scripts/check.sh` and `./scripts/build-dist.sh --verify`. Refresh the controls guide, screenshots and README when implemented.
- **Nano follow-up.** Log physical input and digital playback results under v0.6.0 and panel legibility, including five-pixel captions, under v0.8.0 when a display is available. Keep electrical and battery qualification under v0.9.0.
- **Optional later experiment.** Compare meters off and on using independent pre-volume PCM peaks at up to 8 Hz, fast attack and slower decay. Measure size, missed detents, underruns and battery draw. Omit meters when data or timing is insufficient. Digital peaks cannot establish analog loudness.
