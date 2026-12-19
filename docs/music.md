# Music in the firmware and emulator

| Playing | Paused with volume feedback |
| --- | --- |
| ![Playing at 1:27 of 4:08](screens/playing.png) | ![Paused at the same position with 24% volume](screens/paused.png) |

## Firmware integration

Boot with `Ui::default()` for Home. The integrated player shows Player, and the legacy firmware shows Music. Call `ui.enable_music()` during setup to attach the library command interface, then publish mount state with `ui.set_card_status(status)`. The opt-in also works with `Ui::nano()`, which retains the Nano signal-tool controls. Before opt-in, Music stays offline. `Ui::standalone()` still opens directly to the library for player model tests.

- Route physical rocker events through `ui.rocker_event(event)` before input. Use the same Music handling for physical and Live events. `ui.music_selected()` includes the Home highlight. Use `ui.music_open()` to identify the Music screen.
- After input, drain `ui.take_music()` and `ui.take_library()`. Handle Retry even without a mounted card. Publish listings with `ui.set_music_directory(directory, nested, index, list_id)`. Use a stable list ID across incremental results, supply the restored cursor on Up or Restore, and keep the captured playback order stable across list updates.
- Use `ui.render_with_title(frame, name)` with the highlighted entry's name when browsing and the active track's name on Now Playing. Use `ui.music_playing_index()` for the active queue position. Report transport changes through `ui.music_status(status)`, then drain any resulting Start or Stop. If the output clock supplies track timing, call `ui.set_music_progress(elapsed_ms, duration_ms)` and redraw on the host's display cadence. The playback clocks and bar follow the reported position and hold during pause. The playing indicator changes with the output clock. Send zero duration when the total is unknown. The total shows `--:--` and the bar stays unfilled until the total becomes available. Timing clears on track changes, output failure, and card removal. Discard timing and completion reports from replaced tracks.
- Navigation performs no SD or audio I/O. The host owns read-only media access, output safety, and the gain ramp to `ui.music_volume()`. Preserve the 15% initial music gain independently of bench level. Flush or release stale output on Stop, card removal, or timeout, and arbitrate one output owner when a signal tool starts. The wake input is consumed by the UI.

## Scanning and formats

The desktop and browser emulator present a read-only virtual FAT32 SD card to the firmware. Drop a folder onto the desktop window, use `--firmware player.bin --sd PATH`, or expand **Firmware & virtual SD** on the web. Changing the card restarts the firmware. [Emulator controls](../sim/README.md#music)

The selected build reads sectors, indexes files and decodes audio. Use the integrated player for WAV, FLAC and MP3. Smaller builds support fewer formats. Browse **Player → Folders → SD Card** or **Music → Folders → SD Card** depending on the build. [Board library](board-library.md) · [MP3 support](board-mp3.md)

## Offline validation

Build the integrated player and run the [Virtual Nano tests](virtual-nano.md#offline-regression) to check the OLED, controls and virtual SD decoding without hardware.
