# Music in Home and on the desktop simulator

## Firmware integration

Boot with `Ui::default()` for Home with Music highlighted. Call `ui.enable_music()` during setup to attach the library command interface, then publish mount state with `ui.set_card_status(status)`. The opt-in also works with `Ui::nano()`, which retains the Nano signal-tool controls. Before opt-in, Music stays offline. `Ui::standalone()` still opens directly to the library for the simulator and player model.

- Route physical rocker events through `ui.rocker_event(event)` before input. Use the same Music handling for physical and Live events. `ui.music_selected()` includes the Home highlight. Use `ui.music_open()` to identify the Music screen.
- After input, drain `ui.take_music()` and `ui.take_library()`. Handle Retry even without a mounted card. Publish listings with `ui.set_music_directory(directory, nested, index, list_id)`. Use a stable list ID across incremental results, supply the restored cursor on Up or Restore, and keep the captured playback order stable across list updates.
- Use `ui.render_with_title(frame, name)` with the highlighted entry's name when browsing and the active track's name on Now Playing. Use `ui.music_playing_index()` for the active queue position. Report transport changes through `ui.music_status(status)`, then drain any resulting Start or Stop. If the output clock supplies track timing, call `ui.set_music_progress(elapsed_ms, duration_ms)` and redraw on the host's display cadence. The bar follows the reported position, holds during pause, and clears on track changes, output failure, and card removal. A zero duration clears the bar. Discard timing and completion reports from replaced tracks.
- Navigation performs no SD or audio I/O. The host owns read-only media access, output safety, and the gain ramp to `ui.music_volume()`. Preserve the 15% initial music gain independently of bench level. Flush or release stale output on Stop, card removal, or timeout, and arbitrate one output owner when a signal tool starts. The wake input is consumed by the UI.

## Desktop simulator

EchoLab opens silently in **Music → Library**, with **Folders** selected. Drag a folder onto the simulator or supply one at launch. Back takes you to Home, where Music reopens the browser at the last selection. The optional `--diagnostics` flag starts at the original Sine Tone menu. The Live and Bench commands retain their entry points.

```sh
cargo run --offline --locked -p echolab-sim -- --music "$HOME/Music"
```

| Screen | Turn the wheel | Click or hold the wheel | Play and rocker |
|---|---|---|---|
| Library or folder | Move the highlight | Click to open a group or play a track. Hold to return to the parent cursor. | Play opens the active session or starts the highlighted track. The rocker pages through entries. |
| Now Playing | Adjust music volume | Click to browse while the track plays. Hold to stop and return to the track. | Play pauses or resumes. The rocker skips within the captured list. |

Use arrow keys for the wheel, Return to click, Esc or Backspace to go Back, Space for Play, and brackets for the rocker. Clicking the playing track from any view brings up Now Playing. Clicking a different track replaces playback. Natural completion advances to the next track and stops at the end of the captured list. The captured order stays fixed as results arrive.

Music starts at 15% linear gain. The knob changes the target in one-percentage-point steps with a brief OLED value. The native player ramps to that target in 40 ms when starting, resuming, or changing gain. Focus loss and Screen Timeout release music output. The target carries over across tracks, focus changes and screen wake.

## Scanning and formats

- Folders publishes sorted batches of up to 32 inspected entries. It lists folders first and keeps the highlighted path as entries arrive. A directory can contain up to 4,096 inspected entries. Larger folders expose the bounded first results. Hidden entries and symlinks are skipped. A root monitor detects disappearance and remount, cancels stale work, and releases playback.
- The background index publishes partial Artists, Albums and All Tracks lists. **Artists** uses the effective album artist, and albums group by title and album artist. Tracks within an album sort by disc, track number, then title. Duplicate titles carry relative path labels, subject to OLED truncation.
- The index recognizes bounded WAV RIFF INFO tags. Missing, unreadable or malformed tags and FLAC/MP3 use filename, Unknown Artist and Unknown Album fallbacks. The in-memory index covers up to 2,048 tracks, 65,535 bytes of interned text and 32,768 inspected entries, whichever limit arrives first. Folders remains usable when the metadata index reaches capacity. Folder and indexing progress is shown in the desktop window title. Drop the folder again to refresh its index after editing files in place.
- On macOS, Symphonia decodes WAV, FLAC or MP3 into complete PCM on a worker before AVAudioPlayer starts. Source files are capped at 64 MiB and decoded PCM at 128 MiB. Playback supports mono and stereo input from 8–192 kHz. Stop or track replacement cancels preparation and discards its result. Filesystem reads already in progress may finish before cancellation is observed. Native player creation runs on the event thread. Other desktop systems support browsing and silent previews.

## Offline validation

These commands open a mounted folder's browser and render a paused track. Headless Music previews check file availability and simulate transport without opening audio output.

```sh
cargo run --offline --locked -p echolab-sim -- --music "$album" --oled /tmp/library.png select
cargo run --offline --locked -p echolab-sim -- --music "$album" --oled /tmp/paused.png select play play
cargo test --offline --locked -p echolab -p echolab-sim --lib --bins --test headless
cargo test --offline --locked -p echolab-sim --bin echolab-sim offline_scan_timing -- --ignored --nocapture
```

One macOS debug run used 24 and 1,800 root WAV-name fixtures, plus 35 tracks in a chain of nested folders. The files deliberately use empty payloads for scan and transport timing.

| Root tracks | Browser setup | First selectable track | Silent Play command | Full scan | Worst scan poll and input | Silent Stop | First result on re-entry |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 24 | 0.25 ms | 12.15 ms | 0.07 ms | 28.06 ms | 0.57 ms | 0.01 ms | 7.95 ms |
| 1,800 | 0.03 ms | 9.64 ms | 0.04 ms | 821.57 ms | 13.46 ms | 1.12 ms | 8.13 ms |

These timings cover the host browser, scan workers, and silent transport commands. File fragmentation, peak RAM, time to first PCM, native output latency, underruns, and identical-media stock comparison remain unmeasured. The simulator leaves Nano streaming and hardware verification to the board integration.
