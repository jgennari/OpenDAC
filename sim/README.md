# OpenDAC simulator

The native desktop and WebAssembly builds share the Rust menu, 128 × 32 OLED framebuffer, panel and signal generators. Both can run the signal tools and Bench Test without a device.

Use [Virtual Nano](../docs/virtual-nano.md) to run a local OpenDAC firmware binary on desktop or in the browser. OpenDAC Live controls a connected device.

## Browser

With Rust through rustup, Bash and Python 3, run from the repository root.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
python3 -m http.server 8000 --bind 127.0.0.1 --directory target/web
```

Open [localhost:8000](http://localhost:8000/). The browser opens silently on Home with **Player** highlighted. Click the simulator to focus it before using keyboard shortcuts. Use **Choose music folder** to load files, then open **Player** to browse. Use a localhost or HTTPS origin in a WebHID-capable browser for OpenDAC Live. The native build provides loader controls, standalone USB commands, headless PNG snapshots and local WAV export. [Web build and hosting guide](web/README.md)

## Native desktop

Run from the repository root with Rust and Cargo and your platform's build tools. The workflows use Rust 1.96.0.

```sh
cargo run --locked -p echolab-sim
```

| Platform | Build and runtime requirements |
|---|---|
| macOS | Apple command-line build tools for a source build. The packaged Finder app targets Apple Silicon and is ad-hoc signed without Apple notarization. |
| Windows | Windows desktop and WASAPI for audio. For the MSVC Rust toolchain, install the Visual Studio C++ build tools and Windows SDK. The workflow targets x86-64 and produces an unsigned executable. |
| Linux | X11 or XWayland, ALSA for audio and hidraw access for OpenDAC Live. For source builds on Debian or Ubuntu, install a C toolchain, `libasound2-dev`, `libudev-dev` and `pkg-config`. The workflow targets x86-64 on Ubuntu 24.04 and its package requires a compatible glibc. |

The desktop workflows are configured to run tests and headless packaging checks. Desktop audio output and USB device access require separate runtime validation. See the [project guide](../README.md#native-desktop) for building a Finder app and the [release guide](../docs/releases.md) for CI artifacts, tagged packaging, checksums and manual Pages deployment.

The native app opens silently in **Player → Library**, with **Folders** selected. At the library root, hold the wheel or press **Esc** to go Home with **Player** highlighted. Click **Player** from Home to return to the library. To open Tools with **Sine Tone** highlighted, run `cargo run --locked -p echolab-sim -- --diagnostics`.

### Local release refresh

`scripts/live-size.sh --menu`, `scripts/live-size.sh --flac`, `scripts/live-size.sh --player`, and `scripts/live-package.sh` refresh the native simulator after firmware verification. This also covers `scripts/deploy.sh check` and `scripts/deploy.sh install` through the menu check. The refresh uses cached Cargo dependencies and the workspace lockfile. On macOS it runs `scripts/mac-app.sh --offline` to update and ad-hoc sign `target/release/OpenDAC.app`. On other platforms it builds `target/release/echolab-sim` (`.exe` on Windows). These paths stay under the repository's `target/release` even when the firmware uses a separate `CARGO_TARGET_DIR`. Quit and reopen any running simulator to pick up the new build.

Plain `cargo build` includes the shared core and simulator. `cargo build --release` updates the executable only. To refresh a Finder bundle directly, run `scripts/mac-app.sh` or add `--offline` to use cached dependencies. A standalone Cortex-M3 Cargo build, the diagnostic-only size checks, and `scripts/web.sh` leave the native release alone. Firmware checks and packaging work without USB. On-device installation still requires an explicit deployment command.

## Controls

For a tone, open **Tools → Sine Tone** from Home. Set the system output volume low. Press Next for 1 kHz, then press **Space** to start the continuous tone. Turn the wheel to retune it and press **Space** again to stop.

The player starts with the wheel on the left and buttons above. Press **R** to switch to the wheel on the right and buttons below. From left to right, the buttons are Play/Pause, Previous and Next with the wheel on the left, or Previous, Next and Play/Pause with the wheel on the right. The OLED stays upright. Rotation preserves playback, selection and sleep state. Drag down to advance and up to go back through a list in either orientation.

| Action | Mouse or trackpad | Keyboard |
|---|---|---|
| Turn | Scroll over the wheel or drag it vertically | Up / Left for previous, Down / Right for next |
| Select | Click the wheel | Return |
| Back | Hold the wheel for 550 ms | Hold Return, press Esc or press Backspace |
| Previous / next | Left / right end of the rocker | `[` / `]` |
| Play / Pause or Stop | Short button near the wheel | Space |

## Bench Test

Open **Tools → Bench Test**, then press **Space** or Play. Follow the current signal and progress on the OLED. The test stops automatically after 30 seconds. Press Play again to stop early.

| Elapsed time | Signal |
|---|---|
| 0–4 s | Left, right, both in phase, then right inverted |
| 4–7 s | 1 kHz sine, then square, triangle and saw at 440 Hz |
| 7–10 s | White, pink and brown noise, then A4 at 440 Hz |
| 10–20 s | Linear sweep from 20 Hz to 20 kHz |
| 20–30 s | Logarithmic sweep over the same range |

In simulator mode the test plays through the host audio output. Start with the system volume low.

## Live Device

Connect a bench Nano running OpenDAC Live firmware with a USB data cable. The simulator also accepts legacy EchoLab Live firmware. Live uses the shared test USB ID `1209:0001` for private bench use. Keep headphones and speakers disconnected from the Nano pending electrical qualification. [Firmware setup and bench notes](../docs/menu.md#build-and-use-live-device) · [Bench audio controls](../docs/bench.md#local-controls-and-live) · [pid.codes test PID](https://pid.codes/1209/0001/)

- **Native desktop.** The upper-left **Target** menu starts on **Simulator**. When exactly one compatible Nano is detected, select **OpenDAC Nano** to connect. Plugging in a device leaves the simulator active. Linux users need permission to open the Nano's hidraw node.
- **Browser.** On localhost or HTTPS, use a browser with WebHID. Open **Target**, choose **OpenDAC Nano**, and grant access to one device in the browser chooser. After a disconnect, return to **Simulator** and choose the Nano again to reconnect.

To launch the native app directly into Live Device, run the following.

```sh
cargo run --locked -p echolab-sim -- --live
```

Connection details appear in the native window title or the browser's status area. Once connected, the panel mirrors the Nano's screen, including when no physical OLED is attached. Use the wheel, rocker and play button on the panel, or the corresponding keyboard controls above. **R** changes the panel orientation. Choose **Simulator** to return to local mode.

In OpenDAC Live mode, inputs go to the Nano. Return to **Simulator** for local playback and music folder selection.

### Reboot into Rockchip USB Loader on desktop

With Live Device connected, click **Boot to Loader** and then **Confirm Loader**. Choose **Cancel** to keep using the Nano. This sends a reboot request over the current USB connection and leaves both firmware slots unchanged.

The window title reports whether the Nano acknowledged the request. The mirror disconnects while Loader is active and reconnects when OpenDAC Live starts again. Before using a flashing tool, [verify Loader separately](../docs/usb-loader-return.md) even if the request timed out.

### Standalone desktop USB commands

Close the OpenDAC Live window before running a standalone USB command.

```sh
cargo run --locked -p echolab-sim -- --live-log
```

The log shows device status, OLED health, the input counter, uptime, frame revision and the DAC ID when available. DAC identification is unavailable in the silent menu firmware.

The desktop CLI also provides a one-shot health check used by the deployment workflow on macOS.

```sh
target/debug/echolab-sim --live-health
```

The check requires one OpenDAC Live device, increasing diagnostic uptime and a complete framebuffer from a single revision. It prints one JSON line with `dac_id` (three byte values or `null`), `checksum` (unsigned FNV-1a over the 512 framebuffer bytes in wire order), `flags` and `uptime_ms`. A failed check exits nonzero and reports the error on stderr.

Use the loader command to explicitly request that the Nano reboot into its loader.

```sh
cargo run --locked -p echolab-sim -- --live-loader
```

## Music

On desktop, drop a music folder onto the simulator or pass it on launch. The following example uses a POSIX shell.

```sh
cargo run --locked -p echolab-sim -- --music "$HOME/Music"
```

On the web, click **Choose music folder** and open **Player**. Files stay in the browser, which plays WAV, FLAC or MP3 according to its codec support. Native playback decodes these formats with Symphonia. Both builds use WAV RIFF INFO tags when available and fall back to filename, Unknown Artist and Unknown Album when tags are unavailable. [Music indexing and macOS format limits](../docs/music.md#scanning-and-formats)

Choose **Folders**, **Files**, **Artists** or **Albums**. The dots mark the selected category and a chevron marks an entry you can open. Under **Folders**, select **Local Folder** to browse the directory you chose. **Files**, **Artists** and **Albums** open the library index directly. Turn to move the highlight and click to open a group or play a track. In Now Playing, turn to change volume, click to browse while the track plays, or hold to stop and return to the track. **Space** pauses or resumes in Now Playing and brings the active session back from the library.

## Tools

- **Sine Tone** starts with 1 Hz steps. Click to switch between 1 Hz and 100 Hz. The range is 20 Hz to 20 kHz.
- **Note to Hz** previews equal-tempered pitches from A0 to C8, rounded to whole Hz. Click to apply a note. The header shows the active frequency used for playback.
- **Waveform** lets you turn through square, triangle, saw and sine. Click to tune with the same frequency and step controls as Sine Tone. Back returns to shape selection.
- **Noise** offers white, pink and brown.
- **Sweep** runs from 20 Hz to 20 kHz in ten seconds. Choose linear or logarithmic.
- **Stereo Check** offers left only, right only, both in phase and right inverted. All use a 1 kHz sine.
- **[Bench Test](#bench-test)** runs the 30-second sequence and keeps the display awake during playback.

On Home and in Tools, the wheel and rocker move through the list. The tall dot marks the current selection. On Noise, Sweep and Stereo Check, turn or use Previous / Next to choose a signal. Click or go Back to return to Tools with that tool highlighted. On Sine Tone, Note to Hz and Waveform, Previous / Next changes the shared frequency preset.

## Settings

Settings last for the current session. Turn to choose a setting, click to open it, then turn to choose a value and click to confirm. Hold the wheel or press **Esc** to cancel a change and return to the settings list.

- **Screen Timeout** offers Always On (default), 15, 30 or 60 seconds. The first input after blanking wakes the display.
- **Auto Advance** is On by default. Turn it Off to stop at the end of the current track. Previous and Next still work.
- **Volume Limit** caps the player’s digital gain at 25%, 50%, 75% or 100% (default). Playback starts at 15% gain. Lowering the limit also lowers any current gain above the cap.

## Signal playback

The following controls apply to test signals. Play in Tools uses the highlighted tool’s current selection. On Notes, turn to choose a pitch and click to apply it to Sine Tone. Screen Timeout only changes the display timeout.

The status indicator sits below the device. Changing a value never starts audio. Navigating to another screen, changing signal type, screen timeout, focus loss and closing the window all stop playback.

- **Tones and waveforms** continue until stopped. Enter Sine Tone or the tuning page of Waveform before pressing Play. Turn to change frequency live, click to change step size or use Previous / Next for presets.
- **Noise and Stereo Check** run once for two seconds. **Sweep** runs once for ten seconds. Press Play again to repeat.

The browser uses Web Audio for signals, and the native app uses the macOS audio queue or CPAL on Windows and Linux. Live preview streams at one quarter of the source amplitude. Native headless export writes a higher-level WAV. [Signal levels and limits](../docs/audio.md)

## Headless verification

The window and native headless modes use the same allocation-free UI and packed 512-byte framebuffer. Use `--snapshot` for the full panel at 2× scale or `--oled` for an exact 128 × 32 black-and-white PNG. Both run without a window, audio output or device. The examples use POSIX shell paths. [Shared UI source](../src/ui/mod.rs)

```sh
cargo test --locked -p echolab -p echolab-sim
cargo run --locked -p echolab-sim -- --snapshot /tmp/opendac-library.png
cargo run --locked -p echolab-sim -- --snapshot /tmp/opendac-wheel-right.png rotate
cargo run --locked -p echolab-sim -- --oled /tmp/tone.png back 1 select select next
cargo run --locked -p echolab-sim -- --oled /tmp/bench.png back 1 select 6 select
cargo run --locked -p echolab-sim -- --oled /tmp/blank.png back -1 select select 1 select wait=15000
cargo run --locked -p echolab-sim -- --oled /tmp/awake.png back -1 select select 1 select wait=15000 select
```

Each command starts fresh. Actions run left to right. Each `rotate` toggles the case orientation for `--snapshot` and leaves `--oled` unchanged. Signed integers turn the wheel by that many detents. Use `select`, `back`, `prev` and `next` to navigate. Use `wait=MS` to advance the UI timer and `hello` to render the Hello framebuffer. The last two examples set a 15-second timeout to show blanking and wake-only input.

For a folder containing tracks and no subfolders, set `album` to its path and preview a paused track. Music `play` simulates transport without decoding or playing audio.

```sh
cargo run --locked -p echolab-sim -- --music "$album" --oled /tmp/paused.png select select play play
```

Use `export` to write an `opendac-*.wav` signal file. The macOS app bundle saves exports in `~/Music/OpenDAC`. Command-line runs save them in the current directory. For test signals, headless `play` remains a silent alias for `export`.

To export pink noise, a log sweep or a stereo polarity check, run these commands from the repository root.

```sh
cargo run --locked -p echolab-sim -- --oled /tmp/pink.png back 1 select 3 select 1 export
cargo run --locked -p echolab-sim -- --oled /tmp/log.png back 1 select 4 select 1 export
cargo run --locked -p echolab-sim -- --oled /tmp/polarity.png back 1 select 5 select 3 export
```

The [physical design](../docs/device.md) uses an 84 × 23 mm chassis at 12 logical pixels per millimeter. Resize the window to scale the scene. The screen uses the shared framebuffer and nearest-neighbor sampling.
