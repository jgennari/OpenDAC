# Music in the firmware and emulator

## Now Playing

Since v0.2.4, the player title spans the top row. In v0.5.1, long titles initially show both ends. After 1.1 seconds the selected title pans once and returns to the compact view. Input or a track change resets the pan. Playback started from Folders retains up to 40 UTF-8 bytes of the file label for Now Playing. Catalog titles follow the catalog’s existing limits.

The second row shows `FLAC 16 BIT`, `FLAC 24 BIT`, `MP3` or `WAV 1536 KBPS` based on the detected format. The WAV figure is the PCM bitrate for 48 kHz, 16-bit stereo. Animated bars become a pause symbol when playback pauses. The row also shows `READY` or `AUDIO ERROR` when applicable. Turning the wheel briefly shows the volume percentage. The progress bar and clocks below show elapsed time and total duration. An unknown duration appears as `--:--`.

Click the wheel to browse while playback continues. Previous and Next skip tracks, and Play pauses or resumes.

On the standard player, the wheel controls both CS43131 channels together. Zero mutes. From 1% to 100%, the wheel spans −72.5 dB to 0 dB in equal dB steps rounded to 0.5 dB. Both DMA paths carry PCM at unity gain. **Settings → Volume Limit** caps the wheel at 25, 50, 75 or 100%. A new headphone session caps its starting target at 15%. Playback starts muted and ramps from −72.5 dB once PCM buffers. Pause mutes and resume ramps from minimum again. The standard player boots idle with codec IRQ selected. The emulator runs the exact same engine; its simulator applies the modeled CS43131 attenuation and mute to host output, and a new session starts at no more than 15%. [Hardware playback behavior](../firmware/hardware-player-build.md#playback-and-qualification-modes)

The earlier Now Playing layout, used through v0.2.3, is shown below.

| Playing | Paused with volume feedback |
| --- | --- |
| ![Playing at 1:27 of 4:08](../simulator/screens/playing.png) | ![Paused at the same position with 24% volume](../simulator/screens/paused.png) |

## Library navigation

The four-row Library introduced in v0.2.2 keeps the **Folders**, **Files**, **Artists** and **Albums** entry tiles. Open **SD Card** from Folders, or choose a catalog view. A nonempty list shows up to four rows with no header. Each row has a folder or music note icon. The `>` marks the selected row. File labels omit WAV, FLAC and MP3 extensions. Leave a long label selected for about a second to begin scrolling it. Input resets the scroll.

Turn the wheel one detent or tap Previous or Next to move one entry. Crossing the fourth visible row shows the next group of up to four. The integrated player loads folder pages of eight entries and catalog windows of up to 32 records, subject to the shared label space. Each loaded window can span several display groups. Click to open a group or play a track. Hold the wheel to go Back. [Loading and playback limits](../history/large-card.md#browsing-on-nano) · [Rocker history](../history/top-button-navigation.md)

### Duplicate titles

In **Files** and the track lists under **Albums** and **Artists**, identical catalog titles in the same loaded window get a hint at the start of the row. For example, two tracks tagged “Lullaby” can show `TAKE1 LULLABY` and `TAKE2 LULLABY`. If the filename stems coincide, the player uses a folder alias, such as `DIR LIVE LULLABY` and `DIR STUDIO LULLABY`. The hint is visible on the first draw and moves with the title when the selected row scrolls.

The hints use the stems of FAT's short aliases so they fit even when the original filenames and paths are long. The player checks the containing folder and can use the top-level folder if containing-folder aliases coincide. It keeps letters, digits, hyphens and ampersands in those hints. If the stored folder aliases still coincide, the player adds a number such as `#02 DIR ALBUM LULLABY`. A number alone covers an empty usable alias. The number is the track's slot in that catalog window.

The OLED folds common Latin accents, shows a box for missing characters and uses a readable filename when a track tag has no usable characters. Duplicate detection compares displayed glyphs, so “Shared” and “Sharéd” receive hints too. The player compares records across the current window, even when the displayed album shows only some of those tracks. Titles unique in the window show their usual label. Folder browsing and Now Playing keep their existing labels. Ordering, selection and the captured playback queue use the original metadata and file keys.

The index still holds up to 32 records and 1,024 bytes of interned tags per window. Hint aliases use a separate fixed 24 bytes per record and 72 bytes for directory breadcrumbs. They require no additional card reads. Longer paths sharing both retained folder aliases use a numbered hint. Duplicate detection is local to the loaded window.

## Firmware integration

Boot with `Ui::default()` for Home. The integrated player shows Player, and the legacy firmware shows Music. Call `ui.enable_music()` during setup to attach the library command interface, then publish mount state with `ui.set_card_status(status)`. The opt-in also works with `Ui::nano()`, which retains the Nano signal-tool controls. Before opt-in, Music stays offline. `Ui::standalone()` still opens directly to the library for player model tests.

- Route physical rocker events through `ui.rocker_event(event)` before input. Use the same Music handling for physical events and USB Control events. `ui.music_selected()` includes the Home highlight. Use `ui.music_open()` to identify the Music screen.
- After input, drain `ui.take_music()` and `ui.take_library()`. Handle Retry even without a mounted card. Publish listings with `ui.set_music_directory(directory, nested, index, list_id)`. Use a stable list ID across incremental results, supply the restored cursor on Up or Restore, and keep the captured playback order stable across list updates.
- Pass four cached labels to `ui.render_music_rows_serviced(frame, rows, service)`, beginning at `ui.music_index() / 4 * 4` within the published list. Pass raw names and use empty strings for missing rows. Tick the UI while a long label is selected and watch `ui.music_scroll_step()` for marquee redraws. Use `ui.render_with_title(frame, name)` for callers that only supply the selected label.
- For Now Playing, put the active track's title in slot `ui.music_index() % 4`. Use `ui.music_playing_index()` for the active queue position. Watch `ui.music_scroll_step()` for redraws of an overflowing title and publish the detected format with `ui.set_music_format(format)` when playback is prepared. Report transport changes through `ui.music_status(status)`, then drain any resulting Start or Stop. If the output clock supplies track timing, call `ui.set_music_progress(elapsed_ms, duration_ms)` and redraw on the host's display cadence. The playback clocks and bar hold during pause. The playing indicator changes with the output clock. Send zero duration when the total is unknown. The total shows `--:--` and the bar stays unfilled until the total becomes available. Timing clears on track changes, output failure, and card removal. Discard timing and completion reports from replaced tracks.
- Navigation performs no SD or audio I/O. The host owns read-only media access and output safety. `ui.music_volume()` provides the limited percentage. Native headphone playback and Virtual Nano's modeled host output both use the linked CS43131 attenuation and mute state. Flush or release stale output on Stop, card removal, or timeout, and arbitrate one output owner when a signal tool starts. The wake input is consumed by the UI.

## Scanning and formats

The desktop and browser emulator present a read-only virtual FAT32 SD card to the firmware. Drop a folder onto the desktop window, use `--firmware opendac-player-TAG.bin --sd PATH`, or use the **Virtual SD card** controls below the web emulator. Changing the card restarts the firmware. [Emulator controls](../../sim/README.md#music)

The player release uses the unified 192 KiB build of `audio-engine-output-irq` for WAV, FLAC and MP3. Smaller historical builds support fewer formats. Browse **Player → Folders → SD Card** or **Music → Folders → SD Card** depending on the build. For admitted formats and DMA routes, see [Hardware IRQ player](../firmware/hardware-player-build.md#playback-and-qualification-modes). [Board library](../firmware/board-library.md) · [MP3 support](../firmware/board-mp3.md)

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
