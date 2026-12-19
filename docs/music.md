# Music in the firmware and simulator

| Playing | Paused with volume feedback |
| --- | --- |
| ![Playing at 1:27 of 4:08](screens/playing.png) | ![Paused at the same position with 24% volume](screens/paused.png) |

## Firmware integration

Boot with `Ui::default()` for Home. The integrated player and simulator show Player, and the legacy firmware shows Music. Call `ui.enable_music()` during setup to attach the library command interface, then publish mount state with `ui.set_card_status(status)`. The opt-in also works with `Ui::nano()`, which retains the Nano signal-tool controls. Before opt-in, Music stays offline. `Ui::standalone()` still opens directly to the library for the simulator and player model.

- Route physical rocker events through `ui.rocker_event(event)` before input. Use the same Music handling for physical and Live events. `ui.music_selected()` includes the Home highlight. Use `ui.music_open()` to identify the Music screen.
- After input, drain `ui.take_music()` and `ui.take_library()`. Handle Retry even without a mounted card. Publish listings with `ui.set_music_directory(directory, nested, index, list_id)`. Use a stable list ID across incremental results, supply the restored cursor on Up or Restore, and keep the captured playback order stable across list updates.
- Use `ui.render_with_title(frame, name)` with the highlighted entry's name when browsing and the active track's name on Now Playing. Use `ui.music_playing_index()` for the active queue position. Report transport changes through `ui.music_status(status)`, then drain any resulting Start or Stop. If the output clock supplies track timing, call `ui.set_music_progress(elapsed_ms, duration_ms)` and redraw on the host's display cadence. The playback clocks and bar follow the reported position and hold during pause. The playing indicator changes with the output clock. Send zero duration when the total is unknown. The total shows `--:--` and the bar stays unfilled until the total becomes available. Timing clears on track changes, output failure, and card removal. Discard timing and completion reports from replaced tracks.
- Navigation performs no SD or audio I/O. The host owns read-only media access, output safety, and the gain ramp to `ui.music_volume()`. Preserve the 15% initial music gain independently of bench level. Flush or release stale output on Stop, card removal, or timeout, and arbitrate one output owner when a signal tool starts. The wake input is consumed by the UI.

## Desktop and web simulators

The native app opens silently in **Player → Library**, with **Folders** selected. Drag a folder onto the window or supply one at launch. Use `--diagnostics` to start in Tools with **Sine Tone** highlighted. [Native setup and controls](../sim/README.md#native-desktop)

```sh
cargo run --offline --locked -p echolab-sim -- --music "$HOME/Music"
```

The web app opens silently on Home with **Player** highlighted. Click **Choose music folder**, select a folder in the browser picker, and open **Player**. The picker requires browser support for directory selection (`webkitdirectory`). Selected files stay local to the browser. Pick the folder again to refresh the selection after editing files. [Web build and hosting guide](../sim/web/README.md)

The library opens on four categories with a page indicator above the selection. **Folders** opens the source picker first. Choose **Local Folder** in the simulator or **SD Card** on the Nano. **Files**, **Artists** and **Albums** open their indexed views directly. From the category screen, Back takes you to Home, where **Player** reopens the library at the last selection.

| Screen | Turn the wheel | Click or hold the wheel | Play and rocker |
|---|---|---|---|
| Library categories | Move the highlight | Click to open the category. Hold to return Home. | The rocker moves one category at a time. |
| Folder or index | Move the highlight | Click to open a group or play a track. Hold to return to the parent cursor. | Play opens the active session or starts the highlighted track. The rocker pages through entries. |
| Now Playing | Adjust music volume | Click to browse while the track plays. Hold to stop and return to the track. | Play pauses or resumes. The rocker skips within the captured list. |

Use arrow keys for the wheel, Return to click, Esc or Backspace to go Back, Space for Play, and brackets for the rocker. Clicking the playing track from any view brings up Now Playing. Clicking a different track replaces playback. Natural completion advances to the next track and stops at the end of the captured list. The captured order stays fixed as results arrive.

Now Playing shows the track, elapsed time on the left, total length on the right, and a progress rail above the clocks. Long tracks use cumulative minutes, for example `75:01`. The bars in the upper right move during playback and become a pause icon when playback is paused. The volume percentage appears beside the icon as you turn the wheel. The Nano FLAC and Player profiles refresh the OLED during playback in small slices between PCM service calls. The 64 KiB menu profile publishes playback redraws through Live Control.

Player starts at 15% linear gain. In Settings, Volume Limit caps this gain at 25%, 50%, 75% or 100% (default). Lowering the cap also reduces any current gain above it. Auto Advance defaults to On. Set it to Off to stop at natural track completion while keeping manual track selection available. Both settings last for the current session. The knob changes the target in one-percentage-point steps with a brief OLED value. On macOS, the player ramps to that target in 40 ms when starting, resuming, or changing gain. On the web, the simulator sets the media element's volume. Focus loss and Screen Timeout release music output. The target carries over across tracks, focus changes and screen wake.

## Scanning and formats

- **Folders** lists folders first and keeps the highlighted path as results arrive. The desktop scanner inspects up to 4,096 entries per directory, skips hidden entries and symlinks, and monitors the root for disappearance or remount. The web picker inspects up to 32,768 selected files and reconstructs folders from their relative paths. It keeps up to 4,096 rows per folder and accepts paths below the selected root of up to 4,096 UTF-8 bytes and 64 components, skipping hidden paths.
- The background index publishes partial **Artists**, **Albums** and **Files** lists. **Artists** uses the effective album artist, and albums group by title and album artist. Tracks within an album sort by disc, track number, then title. Duplicate titles carry relative path labels, subject to OLED truncation.
- The index reads WAV RIFF INFO metadata with limits of 128 chunks and 128 bytes per tag. Missing, unreadable or malformed metadata uses the filename, Unknown Artist and Unknown Album as fallbacks. FLAC and MP3 also use these fallbacks. The in-memory index holds up to 2,048 tracks and 65,535 bytes of interned text. The desktop scanner also caps its walk at 32,768 inspected entries. Folders remains usable when the metadata index reaches capacity. The desktop window title shows scan progress. Drop the folder again to refresh its index after editing files.
- On macOS, Windows and Linux, Symphonia decodes WAV, FLAC or MP3 into complete PCM on a worker. Source files are capped at 64 MiB and decoded PCM at 128 MiB. Playback supports mono and stereo input from 8–192 kHz. Stop or track replacement cancels preparation and discards its result. Filesystem reads already in progress may finish before cancellation is observed. The event thread opens AVAudioPlayer on macOS or CPAL output on Windows and Linux.
- The web library lists WAV, FLAC and MP3 files and plays them directly through a browser media element. Codec support and playback policies depend on the browser. The native decoder's input size, PCM size and sample-rate limits apply to desktop playback.

## Offline validation

These commands open a mounted folder's browser and render a paused track. Headless Music previews check file availability and simulate transport without opening audio output.

```sh
cargo run --offline --locked -p echolab-sim -- --music "$album" --oled /tmp/library.png select select
cargo run --offline --locked -p echolab-sim -- --music "$album" --oled /tmp/paused.png select select play play
cargo test --offline --locked -p echolab -p echolab-sim --lib --bins --test headless
cargo test --offline --locked -p echolab-sim --bin echolab-sim offline_scan_timing -- --ignored --nocapture
```

One macOS debug run used 24 and 1,800 root WAV-name fixtures, plus 35 tracks in a chain of nested folders. The files deliberately use empty payloads for scan and transport timing.

| Root tracks | Browser setup | First selectable track | Silent Play command | Full scan | Worst scan poll and input | Silent Stop | First result on re-entry |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 24 | 0.25 ms | 12.15 ms | 0.07 ms | 28.06 ms | 0.57 ms | 0.01 ms | 7.95 ms |
| 1,800 | 0.03 ms | 9.64 ms | 0.04 ms | 821.57 ms | 13.46 ms | 1.12 ms | 8.13 ms |

These timings cover the host browser, scan workers, and silent transport commands. File fragmentation, peak RAM, time to first PCM, native output latency, underruns, and identical-media stock comparison remain unmeasured. The simulator leaves Nano streaming and hardware verification to the board integration.
