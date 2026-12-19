# OpenDAC

**A pocket audio lab for the FiiO SNOWSKY Echo Nano, written in Rust.**

[![OpenDAC running on macOS with the Nano’s red wheel on the left and the logarithmic sweep selected](docs/simulator.png)](sim/README.md)

[Firmware roadmap](ROADMAP.md) · [Audio tools](docs/bench.md) · [Try the simulator](#try-the-simulator) · [Explore the signals](docs/audio.md) · [See the hardware results](#on-the-nano) · [Build and test](#build-and-test)

OpenDAC started with a small frustration. The Nano has a lovely click wheel, but clicking it mostly turns the player on and off. What if a click opened the highlighted tool, a hold took you back, and the screen stayed on while you worked?

That interaction now runs on a real Nano. The browser and native desktop simulator share the Rust menu, OLED renderer and signal generators. Play music, tune a tone by ear or run a 30-second Bench Test without a Nano.

## Try the simulator

Use [Virtual Nano](docs/virtual-nano.md) to run a local OpenDAC firmware binary on desktop or in the browser. OpenDAC Live controls a connected device.

### Browser

[Launch OpenDAC](https://opendac.io/) or build locally. See the [rename and hosting notes](docs/opendac.md) for compatibility with earlier EchoLab builds.

From the repository root, use Rust through [rustup](https://rustup.rs/), Bash and Python 3 to build and serve the static WebAssembly app.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
python3 -m http.server 8000 --bind 127.0.0.1 --directory target/web
```

Open [localhost:8000](http://localhost:8000/) and click the simulator to focus it. It opens on Home with **Player** highlighted. Use the arrow keys to turn the wheel, **Enter** to select, **Esc** to go back, **Space** to play or stop, and **R** to rotate. Use **Choose music folder** and open **Player** to browse files locally. Playback depends on the browser's media codecs. For static hosting and browser requirements, see the [web guide](sim/web/README.md).

### Native desktop

With Rust and Cargo installed, run this from the repository root on macOS, Windows or Linux. See the [platform requirements](sim/README.md#native-desktop) for build tools and runtime dependencies.

```sh
cargo run --locked -p echolab-sim
```

The native app starts silently in **Player → Library**, with **Folders** selected. Drop a music folder onto the window, or hold the wheel or press **Esc** at the library root to return to Home with **Player** highlighted.

### Try a signal or play music

**Try a 1 kHz tone.** From Home in either simulator, open **Tools → Sine Tone**. Set the system volume low, press `]` to jump from 440 Hz to 1 kHz, then press **Space**. Scroll over the wheel to retune. Press **Space** again to stop.

| ![Home with Player selected](docs/screens/home.png) | ![Tools with Noise selected](docs/screens/tools.png) | ![Noise with Pink selected](docs/screens/noise.png) | ![Settings with Screen Timeout selected](docs/screens/settings.png) |
|:---:|:---:|:---:|:---:|
| Home | Tools | Noise options | Settings |

| ![A4 at 440 Hz](docs/screens/pitch.png) | ![Triangle waveform](docs/screens/wave.png) | ![Right channel inverted](docs/screens/stereo.png) |
|:---:|:---:|:---:|
| Note to Hz | Waveform | Stereo Check |

- **Generate a signal.** Choose sine, square, triangle or saw. Compare white, pink and brown noise. Sweep from 20 Hz to 20 kHz in ten seconds, linearly or logarithmically.
- **Run Bench Test.** Open **Tools → Bench Test** and press **Space**. The OLED tracks the current signal and progress through a 30-second sequence. Press **Space** again to stop early.
- **Check your speakers.** Send a tone to one side at a time, then compare both channels in phase with the right channel inverted.
- **Play an album.** Load a folder of WAV, FLAC or MP3 files. Open **Folders** to browse by filename or **Albums** to browse by tags where available. Click a track to play. In Now Playing, turn the wheel for volume, click to browse, or press **Space** to pause or resume.
- **Make it yours.** Press **R** to rotate the case. Open **Settings** to change the screen timeout, auto advance or player volume limit.

<details>
<summary>Build a Finder app or open a music folder from the terminal</summary>

```sh
./scripts/mac-app.sh
open target/release/OpenDAC.app
```

```sh
cargo run --locked -p echolab-sim -- --music "$HOME/Music"
```

</details>

Local WAV export and headless commands require the native build. Headless WAV exports have a higher digital level than the simulator preview. [Controls guide](sim/README.md) · [Music indexing and macOS format limits](docs/music.md#scanning-and-formats) · [Signal measurements](docs/audio.md) · [Headless export commands](sim/README.md#headless-verification)

## Live Device

Connect a bench Nano running the OpenDAC menu firmware with a USB data cable. In the upper-left **Target** menu, choose **OpenDAC Nano** to mirror the Nano’s 128 × 32 framebuffer and control it with the panel or keyboard. Choose **Simulator** to return to local mode. The mirror also works with the Nano’s OLED disconnected. In the browser, use a WebHID-capable browser on localhost or HTTPS and grant access in the device chooser. Press Play on an audio tool to start output and Play again or Back to stop. Keep headphones and speakers disconnected from the Nano pending electrical qualification. [Live bench controls](docs/bench.md#local-controls-and-live)

Live Device uses the shared USB test ID `1209:0001` for private bench use. Loader controls and standalone USB commands require the native build. To launch the native app in Live mode, run the following. [pid.codes test PID](https://pid.codes/1209/0001/)

```sh
cargo run --locked -p echolab-sim -- --live
```

To reboot the connected Nano over USB, click **Boot to Loader** and then **Confirm Loader**. This works with the OLED disconnected and leaves both firmware slots unchanged. The window waits for OpenDAC Live to return.

Close the Live Device window before using either standalone command.

```sh
cargo run --locked -p echolab-sim -- --live-log
cargo run --locked -p echolab-sim -- --live-loader
```

`--live-log` streams device diagnostics until interrupted. `--live-loader` explicitly requests an experimental reboot into Rockchip USB Loader. A HID acknowledgement confirms receipt. Verify Loader enumeration separately. Both commands require a connected Nano running the menu firmware. The simulator, PNG snapshots and offline checks run without a Nano. [Firmware build and bench notes](docs/menu.md#build-and-use-live-device) · [Loader return experiment](docs/usb-loader-return.md)

## On the Nano

The [integrated player build](docs/firmware-size.md#integrated-player) uses the same Home menu as the simulator and adds [MP3](docs/board-mp3.md), [FLAC](docs/board-library.md#native-flac-firmware) and [USB modes](docs/usb-modes.md). Now Playing shows the title, elapsed time, duration and progress. Animated bars become a pause symbol when playback pauses.

Open **USB** to choose a mode.

- **Live Control** starts by default. Use it for the simulator mirror and Loader.
- **USB DAC** receives stereo 48 kHz PCM16 from the computer.
- **USB File** lets the computer read the SD card. Eject the volume before exiting.

Choosing USB DAC or USB File disconnects the Live mirror. Use the physical Back or Play control to return. The local simulator previews these screens with a Device Only label.

Run `./scripts/live-size.sh --player` for offline checks and a desktop refresh. The 152 KiB image is experimental. Hardware playback and USB interoperability still need verification. The default installer continues to use the smaller WAV build.

The 64 KiB firmware boots into **Home** with **Music** highlighted. Open **Music → Folders → SD Card** to browse a read-only FAT32 SDHC/SDXC card. If the card is missing, click **SD Card** or press Play after insertion to retry. Use [Live](#live-device) for the display while the OLED is broken. For 48 kHz stereo PCM16 WAV, click a file to play. In Now Playing, turn for volume, press Play to pause or resume, use the rocker to skip, click to browse other folders or hold to stop. Artists, Albums and Files scan the card and retain up to 32 WAVs within a shared 1,024-byte text pool. Folders stays available when the index fills. [Scope results and playback limits](docs/phase5.md#wav-on-the-nano) apply. The seven signal tools use direct Play. Screen Timeout is silent.

Our test player is an **Echo Nano HW 1.0.0** originally running **SW 1.6.0**. A standalone Cortex-M3 program drew [Hello, Joey](docs/hello.md) on its OLED. The next build ran the interactive menu. The first try was upside down and took two clicks to move one row. The [calibrated build](docs/menu.md#bench-calibration) passed the same test with the wheel on the left and buttons up.

| Feature | Simulator | Nano hardware |
|---|---|---|
| Menu and 128 × 32 display | Interactive | Verified on USB power |
| Wheel navigation | Scroll, click and hold | One row per detent, click to enter, hold to return |
| [Rocker](docs/adc.md#corrected-menu-on-hardware) | `[` and `]` | Left moves up, right moves down. Both step through presets. |
| Tone editor | Live playback and tuning | Frequency adjustment verified on screen |
| Music and test signals | Playable | [Direct audio tools](docs/bench.md#direct-playback) include the 30-second Bench Test. [Card browsing and WAV status](docs/phase5.md). |
| Power | Simulated screen timeout | [Power policy tested offline](docs/power.md#power-sprint), battery life and shutdown unverified |

> [!WARNING]
> **Experimental firmware.** The board builds have no normal power-off sequence. USB storage is read-only and limited to the integrated player build. We [restored the original firmware](docs/recovery.md) and verified both copies after the first menu tests. Recovery from an arbitrary failed boot is still unproven. Keep experimental images off your daily player.

## Build and test

The [shared core](src) draws a frame in 512 bytes and generates 48 kHz PCM without a heap. The [simulator crate](sim) supplies the case, host audio and music browsing for the desktop and web. The [board code](board/README.md) supplies startup, input sampling and the OLED bus.

`cargo build --locked` at the repository root builds the shared core and native simulator. Add `--release` for a release executable. Use explicit package selection for Cortex-M3 builds, as in the example below.

```sh
# Shared library tests on the host
cargo test --locked -p echolab

# Standalone firmware build
rustup target add thumbv7m-none-eabi
CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true \
  cargo build --locked --release -p echolab-board --bin offline --target thumbv7m-none-eabi \
  --config 'profile.release.package.echolab.opt-level="z"'

# Full checks on macOS
./scripts/check.sh
```

The menu, FLAC and integrated player checks also refresh the local desktop release offline. On macOS they rebuild and sign the Finder app at `target/release/OpenDAC.app`. See [which commands refresh it](sim/README.md#local-release-refresh).

The [legacy menu verifier](docs/menu.md#reproduce-offline) turns a virtual wheel while the CPU is drawing. It decodes the resulting OLED traffic and compares every frame with the desktop renderer. For the hardware investigation, start with the [board map](docs/board-map.md), [loader replay](docs/loader-compat.md) and [audio path](docs/audio-hardware.md).

The [playback test](board/README.md#from-the-menu-to-the-audio-buffer) follows a fragmented WAV from a simulated SD card to the stereo output buffers. The [input tests](docs/adc.md) cover the rocker and Play button with audio disabled.

The GitHub Actions checks use Rust 1.96.0 and are configured to retain successful desktop packages with SHA-256 checksums and a static web artifact for 14 days. Push a stable version tag such as `v1.2.3` to publish tested desktop simulators and a Virtual Nano player archive to GitHub Releases. The newest release also updates OpenDAC.io with the same firmware. GitHub Pages remains manual. See [release and Pages workflows](docs/releases.md), [Actions checks](https://github.com/jgennari/OpenDAC/actions/workflows/check.yml) and [GitHub Releases](https://github.com/jgennari/OpenDAC/releases).

Run `./scripts/readme.sh` to regenerate the simulator captures without opening a window.

See [engineering checks and coverage](docs/quality.md) for the measured gaps, local commands and on-demand GitHub report.
