# OpenDAC emulator

Both native and WebAssembly builds execute Nano firmware. The host provides a virtual board, input controls and audio output.

Use [Virtual Nano](../docs/simulator/virtual-nano.md) to run a local OpenDAC firmware binary on desktop or in the browser. Use [Connected Device](#connected-device) to control a physical Nano.

## Browser

With Rust through rustup, Bash and Node.js, run from the repository root.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
npx --yes http-server target/web -p 8000 -a 127.0.0.1
```

The [release site](https://opendac.io/) boots the latest bundled firmware automatically. On [localhost:8000](http://localhost:8000/), use **Firmware** below the emulator to import an image, then choose **Run**. Click the emulator to focus it before using keyboard shortcuts. [Web build and hosting guide](web/README.md)

## Native desktop

Run from the repository root with Rust and Cargo and your platform's build tools. The workflows use Rust 1.96.0.

```sh
cargo run --locked -p opendac-sim
```

| Platform | Build and runtime requirements |
|---|---|
| macOS | Apple command-line build tools for a source build. The packaged Finder app targets Apple Silicon and is ad-hoc signed without Apple notarization. |
| Windows | Windows desktop and WASAPI for audio. For the MSVC Rust toolchain, install the Visual Studio C++ build tools and Windows SDK. The workflow targets x86-64 and produces an unsigned executable. |
| Linux | X11 or XWayland, ALSA for audio and hidraw access for Connected Device. For source builds on Debian or Ubuntu, install a C toolchain, `libasound2-dev`, `libudev-dev` and `pkg-config`. The workflow targets x86-64 on Ubuntu 24.04 and its package requires a compatible glibc. |

The desktop workflows are configured to run tests and headless packaging checks. Desktop audio output and USB device access require separate runtime validation. See the [project guide](../README.md#native-desktop) for building a Finder app and the [release guide](../docs/releases.md) for CI artifacts, tagged packaging, checksums and Cloudflare deployment.

The **Emulator** target waits for a binary. Click **Open firmware…**, press **F5** or drop a file. Use **F6** to cycle through imported images. Switching back from Connected Device boots the last selected image again.

### Local release refresh

Run `./scripts/build-dist.sh` from the repository root to refresh all local artifacts in `target/dist/`, including the Finder app at `target/dist/OpenDAC.app` on macOS and the web emulator with bundled player firmware. Add `--verify` for exhaustive firmware, browser and simulator checks. The fast default replaces `target/dist/` atomically and records the source commit, dirty state, timings and checksums in `target/dist/manifest.json`; see [AGENTS.md](../AGENTS.md) and the [build map](../docs/build-map.md#local-build-output).

`target/release/` remains Cargo's build directory. `cargo build --locked --release -p opendac-sim` builds a desktop release executable there, and `./scripts/mac-app.sh` builds and ad-hoc signs `target/release/OpenDAC.app`. Add `--offline` to use cached Cargo dependencies. Quit and reopen a running app to pick up a refreshed build. Do not copy files out of `target/release/` by hand; use `build-dist.sh` for the current bundle.

Run `./scripts/player.sh build` to link the unified player ELF, then `./scripts/player.sh check` to verify it and refresh the local desktop release. Set `OPENDAC_REFRESH_SIM=0` for the check to skip the desktop refresh. See the [build map](../docs/build-map.md) for the firmware distribution. The emulator runs the exact same unmodified 192 KiB IRQ player binary used on physical hardware.

## Controls

For a tone in player firmware v0.3.2 or later, open **Tools → Sine Tone** from Home. Set the system output volume low. Press Next for 1 kHz, then press **Space** to start the tone. Turn the wheel to retune it, press **Space** to pause or resume, and press **Esc** to stop.

The player starts with the wheel on the left and buttons above. Press **R** to switch to the wheel on the right and buttons below. From left to right, the buttons are Play/Pause, Previous and Next with the wheel on the left, or Previous, Next and Play/Pause with the wheel on the right. The OLED stays upright. Rotation preserves playback, selection and sleep state. Drag down to advance and up to go back through a list in either orientation.

| Action | Mouse or trackpad | Keyboard |
|---|---|---|
| Turn | Scroll over the wheel or drag it vertically | Up / Left for previous, Down / Right for next |
| Select | Click the wheel | Return |
| Back | Hold the wheel for 550 ms | Hold Return, press Esc or press Backspace |
| Previous / next | Left / right end of the rocker | `[` / `]` |
| Play / Pause | Short button near the wheel | Space |

## Virtual Nano wheel holds

Use the current player in the desktop or web emulator. The wheel and Return share one press. Back still fires once at 550 ms. Continue holding for these actions.

| Time on the emulated clock | What happens |
|---|---|
| 1.5 to under 2.5 s | Release on SLEEP to request standby. A fresh click wakes the player. |
| 2.5 to under 4 s | Release on SHUT DOWN to stay on the screen reached by Back. |
| 4 s | Request USB quiescence. Only a confirmed stop flashes POWERING OFF. |
| Hold **L** separately for 1.5 s | Request Loader entry. Release early to cancel. |

A turn or lost capture cancels the countdown. The guest keeps rendering underneath. The emulator completes the existing five-second GPIO standby hold in accelerated guest time after a Sleep release, so blanking may take a moment. The final two actions use the emulated Control HID interface. Acknowledged Loader entry ends the player session at the simulated handoff. Virtual Nano has no Loader ROM or rail-off model. Reload the player to restart.

Physical controls and Device mode retain their existing behavior. The hardware wheel still requests standby at five seconds. USB shutdown leaves the rails on. There is no verified timed hardware Loader gesture.

Run `./scripts/player.sh build`, then `cargo test --release -p opendac-sim --bin opendac-sim firmware_ui::wheel -- --include-ignored`. Generate the nine native 128 × 32 PBM snapshots in `target/wheel-hold/` with `cargo run -p opendac --example wheel_hold`.

## Bench Test

Open **Tools → Bench Test**, then press **Space** or Play. The test stops automatically after 30 seconds of playback. In player firmware v0.3.2 and later, Play pauses or resumes the sequence and Back stops it early.

| Elapsed time | Signal |
|---|---|
| 0–4 s | Left, right, both in phase, then right inverted |
| 4–7 s | 1 kHz sine, then square, triangle and saw at 440 Hz |
| 7–10 s | White, pink and brown noise, then A4 at 440 Hz |
| 10–20 s | Linear sweep from 20 Hz to 20 kHz |
| 20–30 s | Logarithmic sweep over the same range |

In Emulator mode the test plays through the host audio output. Start with the system volume low.

## Connected Device

Connect a bench Nano running OpenDAC Live firmware with a USB data cable. The emulator accepts both supported firmware identities on the shared test USB ID `1209:0001` for private bench use. Keep headphones and speakers disconnected from the Nano pending electrical qualification. [Hardware player build](../docs/firmware/hardware-player-build.md) · [Bench audio controls](../docs/development/bench.md#local-controls) · [pid.codes test PID](https://pid.codes/1209/0001/)

- **Native desktop.** The upper-left **Target** menu starts on **Emulator**. When exactly one compatible Nano is detected, select **Connected Device** to connect. Plugging in a device leaves the emulator active. Linux users need permission to open the Nano's hidraw node.
- **Browser.** On localhost or HTTPS, use a browser with WebHID. Open **Target**, choose **Connected Device**, and grant access to one device in the browser chooser. After a disconnect, return to **Emulator** and choose **Connected Device** again to reconnect.

To launch the native app directly into Connected Device, run the following.

```sh
cargo run --locked -p opendac-sim -- --device
```

The WebHID chooser shows **OpenDAC Live** or **EchoLab Live** according to the installed firmware. Host USB handling lives in [the device module](src/device.rs), with shared HID framing in [device_protocol.rs](../src/device_protocol.rs).

Connection details and hardware warnings appear beside the native target selector or the browser's status area. Once connected, the panel mirrors the Nano's screen, including when no physical OLED is attached. Use the wheel, rocker and play button on the panel, or the corresponding keyboard controls above. **R** changes the panel orientation. Choose **Emulator** to return to local mode.

In Connected Device, inputs go to the Nano. Return to **Emulator** for local playback and music folder selection.

### Reboot into Rockchip USB Loader on desktop

With the Nano connected, click **Boot to Loader** and then **Confirm Loader**. Choose **Cancel** to keep using the Nano. This sends a reboot request over the current USB connection and leaves both firmware slots unchanged.

The status beside the target selector reports whether the Nano acknowledged the request. The mirror disconnects while Loader is active and reconnects when OpenDAC Live starts again. Before using a flashing tool, [verify Loader separately](../docs/firmware/usb-loader-return.md) even if the request timed out.

### Standalone desktop USB commands

Close the Connected Device window before running a standalone USB command.

```sh
cargo run --locked -p opendac-sim -- --device-log
```

The log shows device status, OLED health, the input counter, uptime, frame revision and the DAC ID when available. DAC identification is unavailable in the silent menu firmware.

The desktop CLI also provides a one-shot health check for macOS, Windows and Linux.

```sh
target/debug/opendac-sim --device-health
```

The check requires one compatible device, increasing diagnostic uptime and a complete framebuffer from a single revision. It prints one JSON line with `dac_id` (three byte values or `null`), `checksum` (unsigned FNV-1a over the 512 framebuffer bytes in wire order), `flags` and `uptime_ms`. A failed check exits nonzero and reports the error on stderr.

Use `--device-size` for the boot-time size proof and `--device-dma` to read a DMA snapshot when supported by the firmware. Use the Loader command to request a reboot into USB Loader.

```sh
cargo run --locked -p opendac-sim -- --device-loader
```

## Music

Drop an audio folder on the desktop window, or add files under **Virtual SD card** below the browser emulator. Mounting media reboots the firmware. Browse **Player → Folders**. See [virtual SD support](../docs/development/music.md#scanning-and-formats).

Starting with v0.2.1 player firmware, tap Previous or Next once per entry in Music lists, including across folder pages. On Now Playing, those buttons skip tracks.

With v0.2.4 player firmware, Now Playing scrolls long titles and shows the detected audio format beside the animated playback bars or pause symbol. The loaded guest or connected Nano firmware determines the layout. [Now Playing guide](../docs/development/music.md#now-playing)

```sh
cargo run --locked --release -p opendac-sim -- --firmware player.bin --sd "$HOME/Music"
```

## Tools

Starting with v0.3.2 player firmware, Play opens the live editor for the selected signal. Turn the wheel to adjust the signal and use Previous / Next for volume within the limit in Settings. Play pauses or resumes and Back stops. Sine Tone, Note to Hz, Waveform and Stereo Check sustain until stopped. Noise plays for two seconds, Sweep for ten seconds and Bench Test for 30 seconds. Older imported players use their own controls.

- **Sine Tone** starts with 1 Hz steps. Click to switch between 1 Hz and 100 Hz. The range is 20 Hz to 20 kHz.
- **Note to Hz** previews equal-tempered pitches from A0 to C8, rounded to whole Hz. Click to apply a note. The header shows the active frequency used for playback.
- **Waveform** lets you turn through square, triangle, saw and sine. Click to tune with the same frequency and step controls as Sine Tone. Back returns to shape selection.
- **Noise** offers white, pink and brown.
- **Sweep** runs from 20 Hz to 20 kHz in ten seconds. Choose linear or logarithmic.
- **Stereo Check** offers left only, right only, both in phase and right inverted. All use a 1 kHz sine.
- **[Bench Test](#bench-test)** runs the 30-second sequence and keeps the display awake during playback.

On Home and in Tools, the wheel and rocker move through the list. The tall dot marks the current selection. Before playback, turn or use Previous / Next on Noise, Sweep and Stereo Check to choose a signal. Click or go Back to return to Tools with that tool highlighted. Before playback, Previous / Next changes the shared frequency preset on Sine Tone, Note to Hz and Waveform.

## Settings

Settings last for the current session. Turn to choose a setting, click to open it, then turn to choose a value and click to confirm. Hold the wheel or press **Esc** to cancel a change and return to the settings list.

- **Screen Timeout** offers Always On (default), 15, 30 or 60 seconds. Play wakes and pauses running audio. When paused or silent, the first input only wakes the display.
- **Auto Advance** is On by default. Turn it Off to stop at the end of the current track. Previous and Next still work.
- **Volume Limit** caps the player’s digital gain at 25%, 50%, 75% or 100% (default). Playback starts at 15% gain. Lowering the limit also lowers any current gain above the cap.

## Headless verification

Supply a Nano binary to capture the emulated OLED or full panel. These commands use the same interpreter as the window and discard audio.

```sh
cargo run --locked --release -p opendac-sim -- --snapshot player.bin /tmp/panel.png rotate
cargo run --locked --release -p opendac-sim -- --oled player.bin /tmp/tone.png 1 select select next
```

Actions run left to right. Signed integers turn the wheel. Use `select`, `back`, `prev`, `next` and `play` for button presses. Use `rotate` to toggle the [case orientation](../docs/development/device.md).
