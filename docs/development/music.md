# Music in the firmware and emulator

## Now Playing

Browsing stays open until the listener chooses to return. Play in the library or Back from Home returns to Now Playing. The [linked playback test](../../sim/tests/nano_endurance.rs) checks six seconds at Home and uninterrupted digital audio while navigating Settings.

The [Virtual Nano hold tests](../../sim/src/firmware_ui/wheel.rs) passed on the feature branch with the linked player. They cover cancellation after Back, standby and wake, shutdown, independent Loader entry and an unsupported guest. See [controls and replay commands](../../sim/README.md#virtual-nano-wheel-holds). For current Nano controls see [sleep and shutdown](059-power.md). Hardware and analog qualification are pending.

Since v0.2.4, the player title spans the top row. Long titles initially show both ends. In the local v0.5.2 trial, the selected library row and Now Playing reveal the full start after 750 ms. The text pans one pixel every 32 ms, holds the final pixels for 768 ms and returns to the compact view. The renderer clips both edges and leaves the row icon in place. Busy displays can skip intermediate pixels. Input or a track change resets the pan. Playback started from Files retains up to 40 UTF-8 bytes of the resolved caption for Now Playing. Catalog titles follow the catalog’s existing limits.

The second row shows the artist or folder next to a fixed play or pause icon. Turn the wheel to see an absolute volume bar with the configured limit and a percentage, MAX or MUTE for 1.2 seconds. The clocks remain visible around the detected format. An unknown duration appears as `--:--`. [Queue metadata limits](051-listening.md)

In the local v0.5.2 Nano build click the wheel to pause or resume. Hold it for 550 ms to browse while playback continues. The preview reads BACK. On a playback error a hold dismisses the error. USB Control keeps its explicit Select (browse) and Back (stop) commands for bench automation. Previous and Next skip tracks. Tap the side Play button to pause or resume, or hold it for 550 ms to stop playback, including while browsing. Releasing after a hold consumes the tap.

On the standard player, the wheel controls both CS43131 channels together. Zero mutes. From 1% to 100%, the wheel spans −72.5 dB to 0 dB in equal dB steps rounded to 0.5 dB. Both DMA paths carry PCM at unity gain. **Settings → Volume Limit** caps the wheel at 25, 50, 75 or 100%. Music starts at 15% on boot and remembers the selected level, including mute, across tracks, Stop, display sleep and wheel standby. Starting a signal tool still caps the shared level at 15%. Playback starts muted and ramps from −72.5 dB once PCM buffers. Pause mutes and resume ramps from minimum again. The standard player boots idle with codec IRQ selected. The emulator runs the exact same engine; its simulator applies the modeled CS43131 attenuation and mute to host output, and restarting the guest restores the boot volume. [Hardware playback behavior](../firmware/hardware-player-build.md#playback-and-qualification-modes)

The earlier Now Playing layout, used through v0.2.3, is shown below.

| Playing | Paused with volume feedback |
| --- | --- |
| ![Playing at 1:27 of 4:08](../simulator/screens/playing.png) | ![Paused at the same position with 24% volume](../simulator/screens/paused.png) |

## Library navigation

On Nano, choose Files, Artists or Albums. Files shows [real directories and their immediate tracks](052-cache.md#folder-track-labels). Only Artists and Albums group tracks by metadata. The desktop library retains its separate Folders view. The heading keeps the parent visible above three rows. The bright band follows the wheel. The play or pause mark stays with the queued track and moves to the heading when that track leaves the screen. Nano Files keeps WAV, FLAC and MP3 extensions.

Turn the wheel one detent or tap Previous or Next to move one entry. The viewport slides as the cursor crosses an edge. The integrated player loads folder pages of eight entries and catalog windows of up to 32 records, subject to the shared label space. Each loaded window can span several display groups. Click to open a group or play a track. Hold the wheel to go Back. [Loading and playback limits](../history/large-card.md#browsing-on-nano) · [Rocker history](../history/top-button-navigation.md)

Nano’s Files view can browse beyond eight nested directories. Back from deeper folders follows the FAT32 parent link and returns to the page and row for the folder you left. Returning from playback restores the track’s original folder and page. The background catalog scan still visits only the first eight directory levels.

### Waiting for storage

On the player, opening Player or waiting for a listing keeps the last published screen. Once a pending frame reaches the renderer, the divider stays still for 250 ms. A pulse up to 12 pixels wide then moves every 100 ms. After 1.5 seconds the heading reads READING SD and the pulse continues at the same cadence. The firmware saves seven pixel rows and leaves the body in the existing framebuffer. Hold feedback takes priority while the wheel is down. If a click starts a listing read, the original header returns on release so the BACK bars do not linger. A synchronous mount can delay input and animation until the next service opportunity.

An unreadable result during the wait shows SD ERROR with a retry or Back hint. A missing card still gets the dedicated insertion prompt. Hold the wheel to go Back. The display changes when the destination has rows or a definitive empty result. The pulse represents activity, not a percentage.

Run `cargo test -p opendac --lib display::reading` for header timing, pixel retention and error recovery. Run `cargo test -p opendac --lib nano_folder_click` to check both preview paths on release. Use the linked player to check a slow card with playback both stopped and active.

### Duplicate titles

In **Files** and the track lists under **Albums** and **Artists**, identical catalog titles in the same loaded window get a hint at the start of the row. For example, two tracks tagged “Lullaby” can show `TAKE1 LULLABY` and `TAKE2 LULLABY`. If the filename stems coincide, the player uses a folder alias, such as `DIR LIVE LULLABY` and `DIR STUDIO LULLABY`. The hint is visible on the first draw and moves with the title when the selected row scrolls.

The hints use the stems of FAT's short aliases so they fit even when the original filenames and paths are long. The player checks the containing folder and can use the top-level folder if containing-folder aliases coincide. It keeps letters, digits, hyphens and ampersands in those hints. If the stored folder aliases still coincide, the player adds a number such as `#02 DIR ALBUM LULLABY`. A number alone covers an empty usable alias. The number is the track's slot in that catalog window.

The OLED folds common Latin accents, shows a box for missing characters and uses a readable filename when a track tag has no usable characters. Duplicate detection compares displayed glyphs, so “Shared” and “Sharéd” receive hints too. The player compares records across the current window, even when the displayed album shows only some of those tracks. Titles unique in the window show their usual label. Folder browsing and Now Playing keep their existing labels. Ordering, selection and the captured playback queue use the original metadata and file keys.

The index still holds up to 32 records and 1,024 bytes of interned tags per window. Hint aliases use a separate fixed 24 bytes per record and 72 bytes for directory breadcrumbs. They require no additional card reads. Longer paths sharing both retained folder aliases use a numbered hint. Duplicate detection is local to the loaded window.

## Firmware integration

Boot with `Ui::default()` for Home. The integrated player shows Player, and the legacy firmware shows Music. Call `ui.enable_music()` during setup to attach the library command interface, then publish mount state with `ui.set_card_status(status)`. The opt-in also works with `Ui::nano()`, which retains the Nano signal-tool controls. Before opt-in, Music stays offline. `Ui::standalone()` still opens directly to the library for player model tests.

- Route physical rocker events through `ui.rocker_event(event)` before input. Use the same Music handling for physical events and USB Control events. `ui.music_selected()` includes the Home highlight. Use `ui.music_open()` to identify the Music screen.
- After input, drain `ui.take_music()` and `ui.take_library()`. Handle Retry even without a mounted card. Publish listings with `ui.set_music_directory(directory, nested, index, list_id)`. Use a stable list ID across incremental results, supply the restored cursor on Up or Restore, and keep the captured playback order stable across list updates.
- Pass the sliding range beginning at `ui.music_viewport_start()` in the first three slots of `ui.render_music_list_serviced` with the parent, row kinds, position and active slot. Pass raw names and use empty strings for missing rows. Tick the UI while a long label is selected and watch `ui.music_scroll_step()` for marquee redraws. Use `ui.render_with_title(frame, name)` for callers that only supply the selected label.
- For Now Playing, put the active track's title in slot 0 and artist or folder in slot 1. Use `ui.music_playing_index()` for the active queue position. Watch `ui.music_scroll_step()` for redraws of an overflowing title and publish the detected format with `ui.set_music_format(format)` when playback is prepared. Report transport changes through `ui.music_status(status)`, then drain any resulting Start or Stop. If the output clock supplies track timing, call `ui.set_music_progress(elapsed_ms, duration_ms)` and redraw on the host's display cadence. The playback clocks and bar hold during pause. The progress strip follows the output clock. Send zero duration when the total is unknown. The total shows `--:--` and the bar stays unfilled until the total becomes available. Timing clears on track changes, output failure, and card removal. Discard timing and completion reports from replaced tracks.
- Navigation performs no SD or audio I/O. The host owns read-only media access and output safety. `ui.music_volume()` provides the limited percentage. Native headphone playback and Virtual Nano's modeled host output both use the linked CS43131 attenuation and mute state. Flush or release stale output on Stop, card removal, or timeout, and arbitrate one output owner when a signal tool starts. The wake input is consumed by the UI.

## Scanning and formats

The desktop and browser emulator present a read-only virtual FAT32 SD card to the firmware. Drop a folder onto the desktop window, use `--firmware opendac-player-TAG.bin --sd PATH`, or use the **Virtual SD card** controls below the web emulator. Changing the card restarts the firmware. [Emulator controls](../../sim/README.md#music)

The player release uses the unified 192 KiB build of `audio-engine-output-irq` for WAV, FLAC and MP3. Smaller historical builds support fewer formats. Browse **Player → Files**. Older images may show a separate SD Card picker. For admitted formats and DMA routes, see [Hardware IRQ player](../firmware/hardware-player-build.md#playback-and-qualification-modes). [Board library](../firmware/board-library.md) · [MP3 support](../firmware/board-mp3.md)

## Offline validation

Build the player with `./scripts/player.sh build`, then run `./scripts/player.sh check` or use the [Virtual Nano tests](../simulator/virtual-nano.md#offline-regression) to check the modeled OLED, controls and virtual SD decoding. Use the [hardware build replays](../firmware/hardware-player-build.md) for the native control and playback paths. Electrical qualification remains pending. [Stereo scope procedure](../verification/measure-tone.md) · [Physical qualification](../history/pinned-deploy.md#rx192-physical-qualification)

### Duplicate-title verification

Run these from the repository root.

```sh
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq --test library_player
cargo test --offline --locked -p opendac-board --lib library::player
./scripts/player.sh build
cargo test --offline --locked --release -p opendac-sim --test nano_endurance duplicate_catalog_titles -- --ignored
```

The board tests cover numbered aliases, window eviction and queue restoration. The linked simulator test compares OLED pixels for filename hints, identical long basenames under different paths, the selected row and a unique title.
