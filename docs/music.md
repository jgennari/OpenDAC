# Music on the desktop simulator

Drag a folder from Finder onto the open simulator window. Alternatively, run this from the repository root.

```sh
cargo run --locked -p echolab-sim -- --music "$HOME/Music"
```

Both open the folder on the OLED **silently**. Without a folder, EchoLab starts on Sine Tone. Turn six steps forward or two back to **Music** and click the wheel. Drop a folder to replace or refresh the current library. The selection lasts for this session.

## Controls

| Action | On the device panel | Keyboard |
|---|---|---|
| Browse entries | Scroll over the wheel or drag it vertically | Arrow keys |
| Open a folder or inspect a track | Click the wheel | Return |
| Play the highlighted track, pause or resume | Press Play | Space |
| Previous or next | Press either end of the top rocker | `[` or `]` |
| Back | Hold the wheel for 550 ms | Esc, Backspace or hold Return |

The library shows one entry at a time, its position and either **FOLDER** or a format. Click a track to see **READY**. On that screen, clicking the wheel also plays, pauses or resumes. **PAUSED** retains the playback position. The wheel stays on the current track until you go Back.

In the browser, Previous and Next step through the list. On the track screen they wrap through tracks in the current folder, skipping subfolders. Switching while playing starts the new track. Switching while paused leaves the new track ready and silent. When a track ends, **FINISHED** stays on screen until you replay it or navigate away.

Back from a track stops playback and returns to its entry. Back from a subfolder restores the parent cursor. Back at the root returns home. Replacing the folder, losing window focus, closing the window or reaching Screen Timeout stops playback and discards the paused position. Timeout defaults to Always On. After blanking, the first input only wakes the display. Save WAV is inactive in Music.

## Files and limits

- EchoLab reads one directory at a time, with folders first, then regular WAV, FLAC and MP3 files sorted by name without regard to case. It skips hidden dot entries and symbolic links inside the folder. The scan limit is 4,096 entries per directory, including skipped entries. Choose a smaller subfolder if the OLED says **FOLDER TOO LARGE**.
- The OLED uses the filename, without tags or cover art. It abbreviates long names, uppercases Latin letters and uses `?` for unsupported characters. Paths on disk stay unchanged.
- On macOS, Symphonia decodes the complete track into 16-bit PCM before AVAudioPlayer starts. Opening a large track can delay input. Limits are 64 MiB per source file and 128 MiB of decoded PCM, mono or stereo at 8–192 kHz. Playback uses a player volume of 0.25. Set the Mac volume low before pressing Play.
- A missing, corrupt, unsupported or oversized track can show **AUDIO ERROR**. Click to retry or choose another track. The terminal gives details. Other desktop systems support browsing with playback unavailable.

## Silent checks

For a folder containing two supported tracks and no subfolders, these commands show the browser, the second track paused and the first track after wrapping forward.

```sh
cargo run --locked -p echolab-sim -- --music "$album" --oled /tmp/library.png
cargo run --locked -p echolab-sim -- --music "$album" --snapshot /tmp/paused.png play next play
cargo run --locked -p echolab-sim -- --music "$album" --oled /tmp/wrapped.png play next next
cargo test --locked -p echolab -p echolab-sim
```

Set `album` to the folder path first. Headless Music uses the real directory listing and a simulated transport. It checks file presence and never decodes or opens an audio device. Outside Music, headless `play` keeps its legacy WAV export behavior. macOS library tests decode generated WAV, FLAC and MP3 fixtures in memory.

## Hardware scope

The shared `no_std` UI owns the wheel navigation, transport requests and OLED layout. A host supplies folder counts, the current filename through `render_with_title`, and playback results. The desktop owns filesystem access, decoding and output. A future board port needs storage, a decoder sized for available memory and an audio driver. The offline board build has no music library or hardware playback.
