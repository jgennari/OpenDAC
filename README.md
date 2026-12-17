# EchoLab

**A pocket audio lab for the FiiO SNOWSKY Echo Nano, written in Rust.**

[![EchoLab running on macOS with the Nano’s red wheel on the left and the logarithmic sweep selected](docs/simulator.png)](sim/README.md)

[Firmware roadmap](ROADMAP.md) · [Audio tools](docs/bench.md) · [Try the simulator](#try-it-on-a-mac) · [Explore the signals](docs/audio.md) · [See the hardware results](#on-the-nano) · [Build and test](#build-and-test)

EchoLab started with a small frustration. The Nano has a lovely click wheel, but clicking it mostly turns the player on and off. What if a click opened the highlighted tool, a hold took you back, and the screen stayed on while you worked?

That interaction now runs on a real Nano. The same Rust code draws the display on a Mac, where you can already play music, tune a tone by ear, or run a 30-second Bench Test.

## Try it on a Mac

Download **EchoLab-macOS** from a [passing build](https://github.com/jgennari/EchoLab/actions/workflows/check.yml) or check [Releases](https://github.com/jgennari/EchoLab/releases) for tagged builds. The app is ad-hoc signed. macOS may block downloaded copies because they lack Apple notarization.

With [Rust and Cargo](https://rustup.rs/) installed, run this from the repository root. No player is required.

```sh
cargo run --locked -p echolab-sim
```

The simulator starts silently in **Music → Library**, with **Folders** selected. Drop a music folder onto the window, or hold the wheel or press **Esc** at the library root to return to Home with **Music** highlighted.

**Try a 1 kHz tone.** From Home, turn three steps forward from **Music** to **Sine Tone** and click the wheel. Set the Mac volume low, press `]` to jump from 440 Hz to 1 kHz, then press **Space**. Scroll over the wheel to retune. Press **Space** again to stop.

| ![A4 at 440 Hz](docs/screens/pitch.png) | ![Triangle waveform](docs/screens/wave.png) | ![Pink noise](docs/screens/noise.png) | ![Right channel inverted](docs/screens/stereo.png) |
|:---:|:---:|:---:|:---:|
| Note to Hz | Waveform | Noise | Stereo Check |

- **Generate a signal.** Choose sine, square, triangle or saw. Compare white, pink and brown noise. Sweep from 20 Hz to 20 kHz in ten seconds, linearly or logarithmically.
- **Run Bench Test.** From Home, turn one step forward from **Music** to **Bench Test**, click the wheel, and press **Space**. The OLED tracks the current signal and progress through a 30-second sequence. Press **Space** again to stop early.
- **Check your speakers.** Send a tone to one side at a time, then compare both channels in phase with the right channel inverted.
- **Play an album.** Drop a folder of WAV, FLAC or MP3 files onto the window. Open **Folders** to browse by filename or **Albums** to browse by tags. Click a track to play. In Now Playing, turn the wheel for volume, click to browse, or press **Space** to pause or resume.
- **Make it yours.** Press **R** to rotate the case. Leave the display on or set a 15, 30 or 60 second timeout.

<details>
<summary>Build a Finder app or open a music folder from the terminal</summary>

```sh
./scripts/mac-app.sh
open target/release/EchoLab.app
```

```sh
cargo run --locked -p echolab-sim -- --music "$HOME/Music"
```

See the [controls guide](sim/README.md), [music format limits](docs/music.md) and [signal measurements](docs/audio.md). [Headless WAV exports](sim/README.md#headless-verification) have a higher digital level than the live preview.

</details>

## Live Device on macOS

Connect a bench Nano running the EchoLab menu firmware with a USB data cable. Choose **EchoLab Nano** from the **Simulator** menu in the upper left to mirror the Nano’s 128 × 32 framebuffer and control it with the panel or keyboard. Choose **Simulator** to return to the simulator. The mirror also works headless, with the Nano’s OLED disconnected. Press Play on an [audio tool](docs/bench.md#local-controls-and-live) to start output. Press Play again or Back to stop. Keep headphones and speakers disconnected pending electrical qualification.

Live Device uses the shared USB test ID `1209:0001` for private bench use. [pid.codes test PID](https://pid.codes/1209/0001/)

```sh
cargo run --locked -p echolab-sim -- --live
```

To reboot the connected Nano over USB, click **Boot to Loader** and then **Confirm Loader**. This works with the OLED disconnected and leaves both firmware slots unchanged. The window waits for EchoLab Live to return.

Close the Live Device window before using either standalone command.

```sh
cargo run --locked -p echolab-sim -- --live-log
cargo run --locked -p echolab-sim -- --live-loader
```

`--live-log` streams device diagnostics until interrupted. `--live-loader` explicitly requests an experimental reboot into Rockchip USB Loader. A HID acknowledgement confirms receipt. Verify Loader enumeration separately. Both commands require a connected Nano running the menu firmware. The simulator, PNG snapshots and offline checks run without a Nano. [Firmware build and bench notes](docs/menu.md#build-and-use-live-device) · [Loader return experiment](docs/usb-loader-return.md)

## On the Nano

The 64 KiB firmware boots into **Home** with **Music** highlighted. Open **Music → Folders** to browse a read-only FAT32 SDHC/SDXC card. Select **Retry** or press Play on the missing-card screen after insertion. Use [Live](#live-device-on-macos) for the display while the OLED is broken. For 48 kHz stereo PCM16 WAV, click a file to play. In Now Playing, turn for volume, press Play to pause or resume, use the rocker to skip, click to browse other folders or hold to stop. Artists, Albums and All Tracks scan the card and retain up to 32 WAVs within a shared 1,024-byte text pool. Folders stays available when the index fills. [Scope results and playback limits](docs/phase5.md#wav-on-the-nano) apply. The seven signal tools use direct Play. Screen Timeout is silent.

Our test player is an **Echo Nano HW 1.0.0** originally running **SW 1.6.0**. A standalone Cortex-M3 program drew [Hello, Joey](docs/hello.md) on its OLED. The next build ran the interactive menu. The first try was upside down and took two clicks to move one row. The [calibrated build](docs/menu.md#bench-calibration) passed the same test with the wheel on the left and buttons up.

| Feature | Mac simulator | Nano hardware |
|---|---|---|
| Menu and 128 × 32 display | Interactive | Verified on USB power |
| Wheel navigation | Scroll, click and hold | One row per detent, click to enter, hold to return |
| [Rocker](docs/adc.md#corrected-menu-on-hardware) | `[` and `]` | Left moves up, right moves down. Both step through presets. |
| Tone editor | Live playback and tuning | Frequency adjustment verified on screen |
| Music and test signals | Playable | [Direct audio tools](docs/bench.md#direct-playback) include the 30-second Bench Test. [Card browsing and WAV status](docs/phase5.md). |
| Power | Simulated screen timeout | [Power policy tested offline](docs/power.md#power-sprint), battery life and shutdown unverified |

> [!WARNING]
> **Experimental firmware.** The board builds have no normal shutdown or USB storage service. We [restored the original firmware](docs/recovery.md) and verified both copies after the first menu tests. Recovery from an arbitrary failed boot is still unproven. Keep experimental images off your daily player.

## Build and test

The [shared core](src) draws a frame in 512 bytes and generates 48 kHz PCM without a heap. The [Mac app](sim) supplies the case, audio output and file browser. The [board code](board/README.md) supplies startup, input sampling and the OLED bus.

```sh
# Shared library tests on the host
cargo test --locked -p echolab

# Full checks on macOS
rustup target add thumbv7m-none-eabi
./scripts/check.sh
```

The [legacy menu verifier](docs/menu.md#reproduce-offline) turns a virtual wheel while the CPU is drawing. It decodes the resulting OLED traffic and compares every frame with the desktop renderer. For the hardware investigation, start with the [board map](docs/board-map.md), [loader replay](docs/loader-compat.md) and [audio path](docs/audio-hardware.md).

The [playback test](board/README.md#from-the-menu-to-the-audio-buffer) follows a fragmented WAV from a simulated SD card to the stereo output buffers. The [input tests](docs/adc.md) cover the rocker and Play button with audio disabled.

GitHub Actions uses Rust 1.96.0. Each successful Mac build keeps a simulator ZIP and SHA-256 checksum for 14 days. Pushing a tag such as `v0.1.0` publishes those files as a GitHub Release once both jobs pass. Firmware images stay out of the downloads.

The captures above use the original diagnostic menu order. Use `--diagnostics` before `--snapshot` or `--oled` when running the legacy action sequences from `scripts/readme.sh`.

See [engineering checks and coverage](docs/quality.md) for the measured gaps, local commands and on-demand GitHub report.
