# OpenDAC · Echo Nano interface review

See the [v0.5.3 simulator and OLED captures](../../README.md#player-screens), [design study comparisons](../development/052-review.md#frame-comparisons) and [v0.5.1 comparison](../verification/interface-v051.md). The inventory below preserves the v0.5.0 baseline.

**Design brief · v0.5.0 · HW 1.0.0**
Can someone pick up the Nano, find an album, play a track and get back to the list without a manual? Start there. Then check whether the same controls make sense when the listener becomes a technician tuning a signal or connecting a computer.

![OpenDAC simulator showing the Nano in its normal orientation](screens/nano/case.png)

Review the display inside the black window and the physical controls. The surrounding desktop toolbar belongs to the simulator. The goal is one-handed use on battery, without a computer or a full card scan before first play.

## Physical canvas

| Constraint | What to design for |
| --- | --- |
| Body | FiiO SNOWSKY ECHO NANO, approximately 84 × 23 × 14 mm and 33.5 g. Horizontal, wheel on the right and buttons below by default. Change **Settings → Display → Wheel position** to use the wheel on the left. |
| OLED | 0.91 inch diagonal, 128 × 32 pixels, 4∶1, monochrome. Assuming square pixels, the active image is roughly 22.4 × 5.6 mm. This is a size estimate, not a panel measurement. |
| Inputs | One detented rotary wheel with a push switch, one two-ended Previous/Next rocker and a separate Play/Pause button near the wheel. No touch input. |
| Processor | Rockchip RK NanoD, dual-core Arm Cortex-M3 class. The player runs in a 224 KiB executable window shared by UI, playback and other firmware code. |
| Connections | microSD, USB-C and a 3.5 mm stereo output driven by a Cirrus Logic CS43131 DAC. |

[FiiO hardware specifications](https://www.fiio.com/ECHONANO_parameters) · [Board evidence](../hardware/board-evidence.md) · [Player architecture](virtual-nano-dual-core.md)

**Design at 1× first.** Use a 128 × 32 frame with integer coordinates and only on/off pixels. The framebuffer is 512 bytes. The current 5 × 7 alphabet uses a six-pixel advance at normal size. That gives about 21 characters across, fewer with icons. Menus use a header, focal value and footer. Lists spend all 32 pixels on four eight-pixel rows. Try a physical-size print alongside enlarged previews.

Use solid shapes, spacing and inversion for emphasis. Avoid relying on color, smoothing or continuous animation. Display updates share time with audio and storage. Show the first static frame before any scroll, including titles that differ only at the end. The current music font skips unsupported characters and can fall back to UNTITLED.

## Controls at a glance

| Gesture | Menus and lists | Now Playing | Live signal |
| --- | --- | --- | --- |
| Turn wheel | Move highlight or change value | Volume | Edit signal |
| Click wheel | Open, select or save | Browse while music continues | Change tuning mode or set note where supported |
| Hold wheel 550 ms | Back or cancel edit | Stop and restore list | Stop and retain edits |
| Rocker left / right | Previous / next item | Previous / next track | Volume down / up |
| Play button | Open Player, start a track or run a highlighted tool | Pause / resume | Pause / resume |

A short wheel press selects on release. Turning while pressed cancels the click and hold. The rocker acts once per release. After screen timeout the first input wakes the display and consumes that action. Avoid assigning longer holds to new functions because the wheel also serves hardware power control.

**Try it in [OpenDAC.io](https://opendac.io/).** Choose the emulator, load a music folder and use the drawn controls. Arrow keys turn the wheel, Return clicks, Esc goes back, brackets operate the rocker and Space presses Play. Use low host volume for signals. The live site may advance beyond this snapshot.

## Current menu

```text
Home
├─ Player → Library
│  ├─ Folders → SD Card → folders and tracks
│  ├─ Files → tracks
│  ├─ Artists → artist → tracks
│  └─ Albums → album → tracks
│     Any track → Now Playing
├─ Tools
│  ├─ Sine Tone
│  ├─ Note to Hz
│  ├─ Waveform → tuning
│  ├─ Noise
│  ├─ Sweep
│  ├─ Stereo Check
│  └─ Bench Test
├─ USB → USB Control / USB DAC / USB File → status
└─ Settings → Screen Timeout / Auto Advance / Volume Limit
```

## Home

The player boots idle and muted. Turn or tap the rocker to cycle through four destinations. The marks beside OPENDAC indicate position. Click to open.

| Player | Tools | USB | Settings |
| --- | --- | --- | --- |
| ![Player](screens/nano/home.png) | ![Tools](screens/nano/home-tools.png) | ![USB](screens/nano/home-usb.png) | ![Settings](screens/nano/home-settings.png) |


## Player

**Shortest folder route** — click Player, Folders, SD Card, then a track. Folders reads FAT32 directories in pages, so playback can start before the whole card is indexed. Files, Artists and Albums use a limited catalog. Groups and duplicate-title hints can be incomplete across catalog windows. Internal music storage is still planned.

| Folders | Files | Artists | Albums |
| --- | --- | --- | --- |
| ![Folders](screens/nano/folders.png) | ![Files](screens/nano/files.png) | ![Artists](screens/nano/artists.png) | ![Albums](screens/nano/albums.png) |

| Source | Folders on card | Artist groups | Album groups |
| --- | --- | --- | --- |
| ![Source](screens/nano/source.png) | ![Folders on card](screens/nano/dirs.png) | ![Artist groups](screens/nano/artist-list.png) | ![Album groups](screens/nano/album-list.png) |

| Track selection | Long selection | Loading |
| --- | --- | --- |
| ![Track selection](screens/nano/tracks.png) | ![Long selection](screens/nano/long.png) | ![Loading](screens/nano/loading.png) |


The arrow marks focus. One detent moves one row. Crossing a four-row boundary replaces the page. Long selections and titles start scrolling after about a second. Known audio extensions are hidden. Identical catalog titles within a window may gain a filename or directory hint.

### Now Playing

| Starting | FLAC 16-bit | Paused | Volume feedback |
| --- | --- | --- | --- |
| ![Starting](screens/nano/ready.png) | ![FLAC 16-bit](screens/nano/playing.png) | ![Paused](screens/nano/paused.png) | ![Volume feedback](screens/nano/volume.png) |

| FLAC 24-bit | MP3 | WAV | Playback failed |
| --- | --- | --- | --- |
| ![FLAC 24-bit](screens/nano/flac24.png) | ![MP3](screens/nano/mp3.png) | ![WAV](screens/nano/wav.png) | ![Playback failed](screens/nano/failed.png) |


Click a track to play. Animated bars become a pause symbol. The clocks show elapsed and total time, with dashes for unknown times. Volume appears for 1.2 seconds. A new headphone session starts at up to 15%, zero mutes and Volume Limit caps adjustments.

Click to browse without stopping. While browsing with a queue, Play returns to Now Playing. Clicking another track replaces the queue. Hold from Now Playing to stop. Auto Advance moves through the queue until its end. Manual skips wrap, and skipping while paused leaves the new track paused.

### Missing media and recovery

| No card at Library | No card at source | Read failure | Too large |
| --- | --- | --- | --- |
| ![No card at Library](screens/nano/no-card.png) | ![No card at source](screens/nano/no-sd.png) | ![Read failure](screens/nano/read.png) | ![Too large](screens/nano/large.png) |

| Retry available | Empty folder | Empty result | Read status |
| --- | --- | --- | --- |
| ![Retry available](screens/nano/empty.png) | ![Empty folder](screens/nano/empty-folder.png) | ![Empty result](screens/nano/empty-list.png) | ![Read status](screens/nano/cannot.png) |


Compare the retry prompt with the plain messages that can appear while another track is playing. Check whether a listener can tell when to wait, click or go back. Physical card removal during playback and recovery without reboot remain open tests.

## Tools

Click to inspect an editor or press Play on a highlighted tool to run it directly. The wheel still edits while playing or paused. The rocker switches to shared volume. Hold to stop. The examples below show each tool entry followed by its editor and relevant states.

### Sine Tone and Note to Hz

| Sine Tone | Fine adjustment | Coarse adjustment |
| --- | --- | --- |
| ![Sine Tone](screens/nano/menu-tone.png) | ![Fine adjustment](screens/nano/tone.png) | ![Coarse adjustment](screens/nano/coarse.png) |

| Note to Hz | Current note | Preview | Applied |
| --- | --- | --- | --- |
| ![Note to Hz](screens/nano/menu-notes.png) | ![Current note](screens/nano/notes.png) | ![Preview](screens/nano/note-new.png) | ![Applied](screens/nano/note-set.png) |


Tune from 20 Hz to 20 kHz. Click to switch between 1 and 100 Hz steps. The idle rocker jumps between presets. Notes span A0–C8. Click to copy the selected pitch to the shared tone frequency. Compare the small header frequency with the larger preview before applying.

### Waveform

| Waveform | Square | Triangle |
| --- | --- | --- |
| ![Waveform](screens/nano/menu-wave.png) | ![Square](screens/nano/wave.png) | ![Triangle](screens/nano/triangle.png) |

| Saw | Sine | Tune shape |
| --- | --- | --- |
| ![Saw](screens/nano/saw.png) | ![Sine](screens/nano/sine.png) | ![Tune shape](screens/nano/tuned.png) |


Turn to choose a shape. Click to tune its frequency. While live, clicks cycle through shape, fine tuning and coarse tuning. While idle, hold to return from tuning to shape selection.

### Noise, Sweep and Stereo Check

| Noise · 2 s | White | Pink | Brown |
| --- | --- | --- | --- |
| ![Noise · 2 s](screens/nano/menu-noise.png) | ![White](screens/nano/noise.png) | ![Pink](screens/nano/pink.png) | ![Brown](screens/nano/brown.png) |

| Sweep · 10 s | Linear | Logarithmic |
| --- | --- | --- |
| ![Sweep · 10 s](screens/nano/menu-sweep.png) | ![Linear](screens/nano/sweep.png) | ![Logarithmic](screens/nano/log.png) |

| Stereo · 1 kHz | Left | Right |
| --- | --- | --- |
| ![Stereo · 1 kHz](screens/nano/menu-stereo.png) | ![Left](screens/nano/stereo.png) | ![Right](screens/nano/right.png) |

| In phase | Right inverted |
| --- | --- |
| ![In phase](screens/nano/phase.png) | ![Right inverted](screens/nano/invert.png) |


Sweeps cover 20 Hz to 20 kHz. Stereo Check, Sine Tone, Note to Hz and Waveform continue until stopped. Noise, Sweep and Bench Test have fixed durations.

### Live feedback and Bench Test

| Playing | Rocker feedback | Paused |
| --- | --- | --- |
| ![Playing](screens/nano/live.png) | ![Rocker feedback](screens/nano/gain.png) | ![Paused](screens/nano/hold.png) |

| Bench Test | Ready | Stage and progress | Replay |
| --- | --- | --- | --- |
| ![Bench Test](screens/nano/menu-bench.png) | ![Ready](screens/nano/bench.png) | ![Stage and progress](screens/nano/running.png) | ![Replay](screens/nano/complete.png) |


Bench Test runs a 30-second sequence of channel checks, tones, waveforms, noise and sweeps. It keeps the screen awake while running. Play pauses, resumes or replays a completed run. Hold to stop early.

## USB

| Control | DAC | File |
| --- | --- | --- |
| ![Control](screens/nano/usb-0.png) | ![DAC](screens/nano/usb-1.png) | ![File](screens/nano/usb-2.png) |

| Active | Waiting for audio | Waiting for host |
| --- | --- | --- |
| ![Active](screens/nano/status-0.png) | ![Waiting for audio](screens/nano/status-1.png) | ![Waiting for host](screens/nano/status-2.png) |

| DAC connected | DAC error | DAC unavailable |
| --- | --- | --- |
| ![DAC connected](screens/nano/connected0.png) | ![DAC error](screens/nano/error0.png) | ![DAC unavailable](screens/nano/unavailable0.png) |

| File connected | File error | File unavailable |
| --- | --- | --- |
| ![File connected](screens/nano/connected1.png) | ![File error](screens/nano/error1.png) | ![File unavailable](screens/nano/unavailable1.png) |


**Control** is the boot default for remote input and display mirroring. **DAC** accepts 48 kHz stereo 16-bit audio from a computer. **File** exposes the card as a read-only disk. Switching to DAC or File releases local playback and reconnects USB. Eject the disk on the computer before leaving File. From a status screen, hold the wheel or press Play to restore Control and return to the USB menu. Real-host qualification remains open.

## Settings

Click to edit, turn or use the rocker to choose, then click to save or hold to cancel. The first column shows the defaults. Saving a lower limit clamps the current volume.

| Screen Timeout | Always on | 30 seconds |
| --- | --- | --- |
| ![Screen Timeout](screens/nano/menu-timeout.png) | ![Always on](screens/nano/timeout.png) | ![30 seconds](screens/nano/changed.png) |

| Auto Advance | On | Off |
| --- | --- | --- |
| ![Auto Advance](screens/nano/menu-advance.png) | ![On](screens/nano/advance.png) | ![Off](screens/nano/manual.png) |

| Volume Limit | 100 percent | 50 percent |
| --- | --- | --- |
| ![Volume Limit](screens/nano/menu-limit.png) | ![100 percent](screens/nano/limit.png) | ![50 percent](screens/nano/capped.png) |

| Display asleep |
| --- |
| ![Display asleep](screens/nano/sleep.png) |


Timeout offers Always On, 15, 30 or 60 seconds. Music can keep playing with a blank display. Auto Advance is On or Off. Volume Limit offers 25, 50, 75 or 100 percent.

## Suggested design review

Give first-time users these tasks without explaining the gestures. Record the first wrong turn, time to first playback, unintended changes to volume or transport, and whether they recover unaided.

1. Find a song by album, play it, browse another folder and return to the current song without restarting it.
2. Distinguish two long titles with the same opening words. Pause, skip, resume and stop. Predict which list and row will return.
3. Set a 50% limit. Let the screen sleep during playback, then try to pause by feel.
4. Start a 1 kHz tone. Lower its volume without changing pitch, then stop it. Use the emulator for this task.
5. Explain how to recover from a missing card and how to leave USB File safely. Walk through the frames if the hardware is unavailable.

**Requested handoff** — prioritize findings by frequency and consequence. For each major issue, show the current frame, proposed 128 × 32 replacement and gesture sequence. Include a navigation map, a reusable pixel font and icon sheet, and a prototype operable with the existing controls. Specify wake, cancel, timeout, error and interrupted playback behavior. Flag any new firmware dependencies separately.

## Evidence and scope

This inventory covers the standard OpenDAC v0.5.0 player at commit `d15b039`. It excludes stock FiiO screens, engineering probe programs, the bootloader and desktop-only controls. Repeated numeric values, animation frames and track names are representative.

- The case, Home, no-card views, tool entries and editors, playing tone, USB choices and initial statuses, and settings were captured with the simulator using the verified player binary.
- Mounted library views, example tracks, transport and error states, live volume and pause, timed bench results, blank display and additional USB outcomes were rendered with the same [UI source](../../src/ui/mod.rs) using sample data and supplied state. The PNGs show UI behavior, not evidence of a connected host or a hardware test.
- The [unloaded v0.4.0 bench run](../verification/v040-nano.md) checked digital behavior over USB. Physical legibility, button feel, battery endurance and analog performance need separate checks. Keep headphones and speakers disconnected from bench hardware pending [electrical qualification](../verification/analog-evidence.md).

[Controls](../firmware/controls.md) · [Music](../development/music.md) · [Live tools](../firmware/live-tools.md) · [USB modes](../firmware/usb-modes.md) · [Renderer](../../src/ui/display.rs) · [GitHub Issues](https://github.com/jgennari/OpenDAC/issues)

## Wheel position

OpenDAC saves the committed wheel position with the other preferences on Internal. The original eight-byte payload (version 1) means Left. Version 2 has the same fields and means Right. A missing or invalid record uses the fresh default of Right. A physical change rotates the OLED and reverses the wheel and rocker inputs. USB Control continues to send logical inputs and mirror upright pixels.

Virtual Nano uses a wheel-right reference for the physical panel. All images control both OLED axes with the same segment and scan commands. **R** turns the case, display and physical inputs together. It leaves the running firmware alone. The desktop app and browser store the case position locally under a SHA-256 digest of the image bytes. The command-line snapshot tool starts wheel-right every time and takes an optional `rotate` action.

Build and test from the repository root.

```sh
./scripts/player.sh build
cargo test -p opendac wheel_position
cargo test --release -p opendac-sim --test nano_endurance wheel_position_survives_cold_boot -- --ignored
./scripts/build-dist.sh --verify
```

On desktop and web, start a fresh image, scroll down to Tools and back up to Player. Check that the rocker ends and bracket keys agree. Press **R** and confirm the screen turns with the case. Restart that image and check the position is retained. A different image should start wheel-right. Set OpenDAC to Left, align the case and repeat the input checks.

On hardware, compare both positions with headphones connected and playback stopped. Check grip, thumb reach, cable clearance and readability in each hand. Allow the preference to save on Internal, restart and verify the display, wheel, rocker and wake behavior. Keep these observations separate from simulator results.
