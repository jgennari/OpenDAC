# OpenDAC

**A pocket audio lab for the FiiO SNOWSKY Echo Nano, written in Rust.**

[![Virtual Nano playing Midnight Train by Joy Bell with stereo meters and a FLAC timeline](docs/simulator/screens/v053/emulator.png)](sim/README.md)

[Player screens](#player-screens) · [Hardware interface guide](docs/simulator/interface.md) · [Design study comparisons](docs/development/052-review.md#frame-comparisons)

[Firmware roadmap](ROADMAP.md) · [Live Signal Tools](docs/firmware/live-tools.md) · [Try the emulator](#try-the-emulator) · [Explore the signals](docs/development/audio.md) · [See the hardware results](#on-the-nano) · [Build and test](#build-and-test)

OpenDAC started with a small frustration. The Nano has a lovely click wheel, but clicking it mostly turns the player on and off. What if a click opened the highlighted tool, a hold took you back, and the screen stayed on while you worked?

That interaction now runs on a real Nano. The browser and desktop emulator run Nano firmware and display the frames it writes to the OLED. The selected build determines the menus, signals and audio formats available.

## Player screens

These captures show the local **v0.5.3** firmware running in Virtual Nano with a generated test album named after the examples in the [interface study](https://opendac-nano-study-jg-821.joeygennari.chatgpt.site/). Each OLED frame is 128 × 32 pixels.

| ![Player highlighted on Home](docs/simulator/screens/v053/home.png) | ![Albums selected in the library](docs/simulator/screens/v053/albums.png) | ![Midnight Train selected in Late Trains](docs/simulator/screens/v053/tracks.png) |
|:---:|:---:|:---:|
| Home | Library | Track list |

| ![Joy Bell, stereo meters and the FLAC 16 timeline](docs/simulator/screens/v053/playing.png) | ![Volume at 25% with playback time still visible](docs/simulator/screens/v053/volume.png) | ![Midnight Train playing while the next track is highlighted](docs/simulator/screens/v053/browsing.png) |
|:---:|:---:|:---:|
| Now Playing | Volume | Browsing during playback |

Click the wheel to play a track. In Now Playing, turn it to adjust volume, click to pause or resume, or hold to browse. The white row follows your selection. The play icon stays with the song you hear. After five seconds without input during playback, the player returns to Now Playing.

## Try the emulator

Use [Virtual Nano](docs/simulator/virtual-nano.md) to run a local OpenDAC firmware binary on desktop or in the browser. Use [Connected Device](#connected-device) to control a physical Nano.

### Browser

[Launch OpenDAC](https://opendac.io/) or build locally. See the [rename and hosting notes](docs/history/opendac.md) for compatibility with earlier EchoLab builds.

From the repository root, use Rust through [rustup](https://rustup.rs/), Bash and Node.js to build and serve the static WebAssembly app.

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
npx --yes http-server target/web -p 8000 -a 127.0.0.1
```

[OpenDAC.io](https://opendac.io/) starts the latest bundled release automatically. Use **Firmware** and **Virtual SD card** below the emulator to change versions or add audio files. For a [local build](http://localhost:8000/) without bundled firmware, import a binary and choose **Run**. Open **Keyboard controls** at the bottom right of the emulator for shortcuts. Focus the emulator before using them. Run `./scripts/web-smoke.sh` after building to test it in Chromium. [Web guide](sim/web/README.md)

### Native desktop

With Rust and Cargo installed, run this from the repository root on macOS, Windows or Linux. See the [platform requirements](sim/README.md#native-desktop) for build tools and runtime dependencies.

```sh
cargo run --locked -p opendac-sim
```

Choose **Open firmware…** or drop a Nano binary onto the window. Extract `opendac-player-v0.4.0.bin` from the [v0.4.0 player archive](https://github.com/jgennari/OpenDAC/releases/tag/v0.4.0). Use **F6** to cycle loaded builds. [Test import and rollback](docs/verification/desktop.md). Drop an audio folder to mount it as a virtual SD card and restart the firmware.

### Try a signal or play music

**Try a 1 kHz tone.** From Home in either emulator, open **Tools → Sine Tone**. Set the system volume low, press `]` to jump from 440 Hz to 1 kHz, then press **Space**. Scroll over the wheel to retune. While the tool is running, use `[` and `]` for volume, **Space** to pause or resume, and **Esc** to stop.

Tones, notes, waveforms and stereo checks continue until you stop them. Noise runs for two seconds per take. Tools share the player's output and **Settings → Volume Limit**.

| ![440 Hz sine tone with 1 Hz tuning steps](docs/simulator/screens/v053/tone.png) | ![A4 at 440 Hz](docs/simulator/screens/v053/notes.png) | ![Triangle waveform](docs/simulator/screens/v053/wave.png) |
|:---:|:---:|:---:|
| Sine Tone | Notes | Waveform |

| ![Two seconds of pink noise](docs/simulator/screens/v053/noise.png) | ![Right channel inverted](docs/simulator/screens/v053/stereo.png) | ![Screen timeout set to Always On](docs/simulator/screens/v053/settings.png) |
|:---:|:---:|:---:|
| Noise | Stereo Check | Settings |

- **Generate a signal.** Choose sine, square, triangle or saw. Compare white, pink and brown noise. Sweep from 20 Hz to 20 kHz in ten seconds, linearly or logarithmically.
- **Run Bench Test.** Open **Tools → Bench Test** and press **Space**. The sequence runs for 30 seconds. Press **Esc** to stop early.
- **Check your speakers.** Send a tone to one side at a time, then compare both channels in phase with the right channel inverted.
- **Play an album.** Load a folder of WAV, FLAC or MP3 files. Open **Player → Files** to follow the SD card's folder structure, or choose **Artists** or **Albums** to browse by tags. Press **Space** while browsing to return to the playing song. On the Nano, hold the side Play button to stop. [Now Playing](docs/development/music.md#now-playing) · [Library navigation](docs/development/music.md#library-navigation)
- **Find tracks with the same title.** The Virtual Nano **Files**, **Albums** and **Artists** track lists prefix duplicate titles with a short filename or folder hint when both tracks are in the loaded catalog window. [Duplicate titles](docs/development/music.md#duplicate-titles)
- **Make it yours.** Press **R** to rotate the case. Open **Settings** to change the screen timeout, auto advance or player volume limit.

<details>
<summary>Build a Finder app or open a music folder from the terminal</summary>

```sh
./scripts/mac-app.sh
open target/release/OpenDAC.app
```

```sh
cargo run --locked -p opendac-sim -- --firmware player.bin --sd "$HOME/Music"
```

</details>

[Controls guide](sim/README.md) · [Virtual SD](docs/development/music.md#scanning-and-formats) · [Signal measurements](docs/development/audio.md) · [Headless PNG capture](sim/README.md#headless-verification)

## Connected Device

Connect a bench Nano running the OpenDAC player firmware with a USB data cable. In the upper-left **Target** menu, choose **Connected Device** to mirror the Nano’s 128 × 32 framebuffer and control it with the panel or keyboard. Choose **Emulator** to return to local mode. The mirror also works with the Nano’s OLED disconnected. In the browser, use a WebHID-capable browser on localhost or HTTPS and grant access in the device chooser. Press Play on an audio tool to start output and Back to stop. Keep headphones and speakers disconnected from the Nano pending electrical qualification. [Device commands](docs/simulator/connected-device.md)

Connected Device uses the shared USB test ID `1209:0001` for private bench use. Loader controls and standalone USB commands require the native build. To launch the native app in Connected Device mode, run the following. [pid.codes test PID](https://pid.codes/1209/0001/)

```sh
cargo run --locked -p opendac-sim -- --device
```

To reboot the connected Nano over USB, click **Boot to Loader** and then **Confirm Loader**. This works with the OLED disconnected and leaves both firmware slots unchanged. The window waits for the device to reconnect.

Close the Connected Device window before using either standalone command.

```sh
cargo run --locked -p opendac-sim -- --device-log
cargo run --locked -p opendac-sim -- --device-loader
```

`--device-log` streams device diagnostics until interrupted. `--device-loader` explicitly requests an experimental reboot into Rockchip USB Loader. A HID acknowledgement confirms receipt. Verify Loader enumeration separately. Both commands require a connected Nano running the menu firmware. The emulator, PNG snapshots and offline checks run without a Nano. [Hardware player build and bench notes](docs/firmware/hardware-player-build.md) · [Loader return experiment](docs/firmware/usb-loader-return.md)

## On the Nano

For a physical playback check, follow the [unloaded Nano bench routine and report template](docs/verification/nano-bench.md). See the [v0.4.0 hardware results](docs/verification/v040-nano.md) for an example.

The [integrated player build](docs/firmware/firmware-size.md#integrated-player) uses the same Home menu as the emulator and adds [MP3](docs/firmware/board-mp3.md), [FLAC](docs/firmware/board-library.md#native-flac-firmware) and [USB modes](docs/firmware/usb-modes.md). Now Playing shows the title, elapsed time, duration and progress. The play symbol beside the title changes to pause.

Open **USB** to choose a mode.

- **USB Control** starts by default. Use it for the emulator mirror and Loader.
- **USB DAC** receives stereo 48 kHz PCM16 from the computer.
- **USB File** lets the computer read the SD card. Eject the volume before exiting.

Choosing USB DAC or USB File disconnects the device mirror. Use the physical Back or Play control to return. USB host enumeration requires hardware.

The standard player boots idle and muted with codec IRQ output selected. Play starts headphone output without a USB command. The wheel controls both codec channels from mute to 0 dB at 100%, subject to **Settings → Volume Limit**. The flashable `.candidate` slot image remains private for bench work. The unloaded full-scale result comes from the private gain-sweep image. [Hardware build](docs/firmware/hardware-player-build.md) · [Unloaded scope results](docs/verification/measure-tone.md#unloaded-full-scale-pcm-results)

Native SD playback uses circular compressed read-ahead and a PCM reserve. For 88.2 and 96 kHz playback, the player gives more service time to a low input buffer and paces louder codec gain steps. The [high-rate SD notes](docs/firmware/hardware-player-build.md#high-rate-sd-buffering) give the host regression command, NTV1 counters and physical bench procedure.

Live Signal Tools use IRQ DMA. The player polls and refills audio during codec volume changes, and finishes I²C framing before attempting verified mute if a transfer times out. The player build and offline bus regression commands are in the [Live Signal Tools verification guide](docs/verification/live-tools.md#physical-nano-v033-volume-fault).

The 64 KiB WAV menu is an earlier bench build. Its card browsing, playback and scope results are recorded in [Phase 5](docs/history/phase5.md).

Our test player is an **Echo Nano HW 1.0.0** originally running **SW 1.6.0**. A standalone Cortex-M3 program drew [Hello, Joey](docs/history/hello.md) on its OLED. The next build ran the interactive menu. The first try was upside down and took two clicks to move one row. The [calibrated build](docs/history/menu.md#bench-calibration) passed the same test with the wheel on the left and buttons up.

| Feature | Emulator | Nano hardware |
|---|---|---|
| Menu and 128 × 32 display | Interactive | Verified on USB power |
| Wheel navigation | Scroll, click and hold | One row per detent, click to enter, hold to return |
| [Rocker](docs/history/adc.md#corrected-menu-on-hardware) | `[` and `]` | Left moves up, right moves down. Both step through presets. |
| Tone editor | Real-time playback and tuning | Frequency adjustment verified on screen |
| Music and test signals | Playable | [Earlier bench results](docs/development/bench.md) cover direct playback. Live Signal Tools still need hardware qualification. |
| Power | Firmware screen timeout | [Power policy tested offline](docs/firmware/power.md#power-sprint), battery life and shutdown unverified |

> [!WARNING]
> **Experimental firmware.** The board builds have no normal power-off sequence. USB storage is read-only and limited to the integrated player build. We [restored the original firmware](docs/recovery.md) and verified both copies after the first menu tests. Recovery from an arbitrary failed boot is still unproven. Keep experimental images off your daily player.

## Build and test

Use the [USB Control shutdown command](docs/firmware/power.md#player-shutdown-over-usb-control) to stop audio, release the card and blank the display. USB status remains available until reset. This leaves the power rails on. [Run the shutdown tests](docs/verification/power.md).

The [session guide](docs/verification/session.md) describes how to exercise Music, Tools and USB handoffs. Failed teardown blocks further sessions until reset.

After a fault and a successful warm restart, use [USB Control crash reports](docs/verification/crash.md) to retrieve and clear the last record. The guide includes ELF audit and fault injection commands. [Core B panic isolation](docs/verification/cal.md) uses a separate fault latch. Install `rustup component add llvm-tools` for the linked audit. Physical retention and analog mute remain unverified.

The player firmware runs the IRQ engine. The [source guide](docs/verification/hygiene.md) covers scheduling, register definitions, unsafe operations and linked replay tests.

The distribution build reports free space before the proof page and peak Core A stack use in `target/dist/manifest.json`. See [player memory checks](docs/verification/metrics.md) to run the linked FLAC restart test on the player ELF and interpret the simulator measurements.

Build the unified player from source with `./scripts/player.sh build` and open the ELF printed by `./scripts/player.sh path`. Try Live Signal Tools from **Tools**, or mount tracks with a shared title and open **Player → Files** to see their hints. Run `./scripts/build-dist.sh --verify` for linked firmware tests and packaged browser checks. [Live Tools verification](docs/verification/live-tools.md) · [Duplicate-title tests](docs/development/music.md#duplicate-title-verification)

Music labels on the OLED draw `&` and `?`, fold common Latin accents, show a box for missing glyphs, and show `UNTITLED` when a nonempty label has no visible glyphs. Run `cargo test -p opendac ui::` for the renderer tests or `./scripts/player.sh build` to try the labels in the emulator.

The [shared core](src) draws a frame in 512 bytes and generates 48 kHz PCM without a heap. The [emulator](sim) supplies the case, virtual SD and PCM output for desktop and web. It shares a [Thumb interpreter](thumb) with the [offline Loader check](docs/cleanup-loader.md). The [board code](board/README.md) supplies startup, input sampling and the OLED bus.

`cargo build --locked` at the repository root builds the shared core and emulator. Use `./scripts/check.sh` for the host suite. For the Cortex-M3 player build, use the [player release recipe](docs/releases.md#reproduce-packaging-locally) or the [hardware player recipe](docs/firmware/hardware-player-build.md). Both can be verified offline.

Run `./scripts/build-dist.sh` to build every local artifact into the single `target/dist/` directory, and `./scripts/build-dist.sh --verify` for exhaustive firmware, browser and simulator verification. See [AGENTS.md](AGENTS.md) and the [local build output](docs/build-map.md#local-build-output).

Public player ZIPs store every file with mode `0644` for desktop extraction. Run `cargo test --offline --locked -p opendac-xtask --test packaging` to check archive verification and staging. On macOS the suite also extracts the ZIP with the system `unzip`. [Player archive verification and v0.3.3 extraction](docs/verification/player-archive.md)

Record changes in [CHANGELOG.md](CHANGELOG.md) under **Unreleased**. Before tagging, [preview the release notes](docs/releases.md#release-notes) and push the versioned entry with the release commit.

Use the [player recipe](docs/development/player-recipe.md) to build the unified player. Run `./scripts/player.sh check` to test the player binary against linked simulator verification, memory bounds, and panic audits. The [hardware checks](docs/deploy.md) use local fixtures. Keep the flashable `.candidate` slot images, `--bench-gain` builds, and replay receipts private; the public raw `.bin` download is for emulator use only until v1.0.0 hardware qualification. See the [documentation index](docs/README.md) for the board map, audio path and earlier bench results.

The GitHub Actions checks use Rust 1.96.0 and are configured to retain successful desktop packages with SHA-256 checksums and a static web artifact for 14 days. A stable version tag publishes tested desktop emulators and a player archive to GitHub Releases. The latest tagged release also updates OpenDAC.io through Cloudflare with the same firmware. [Release workflow guide](docs/releases.md) · [Actions checks](https://github.com/jgennari/OpenDAC/actions/workflows/check.yml) · [GitHub Releases](https://github.com/jgennari/OpenDAC/releases)

See the [OpenDAC build identity](docs/development/build-identity.md) for Cargo package names and saved firmware compatibility.

The local Nano Library now offers **Files → Artists → Albums**. Files shows names as stored, including extensions. Artists and Albums group tracks by tags. See the [20 KiB spike](docs/development/cache-20k.md) for measured cache misses and proposed asynchronous indexing. Page through a large folder and go Back to check the [protected parent page](docs/development/052-cache.md#protected-files-parent). The three-slot cache also retains grouped artist and album listings with visually identical names when they fit. Hold the side Play button for 550 ms to stop. Hold the wheel for five seconds from any screen for [standby](docs/development/052-standby.md). Keep holding through Back. In USB File mode, eject the SD volume on the computer first. Music keeps the selected volume through track changes, Stop, sleep and standby. Restarting restores 15%. Release and click again to wake. Board power stays connected.

On the local Nano build, pause on a [long navigation label](docs/development/052-cards.md) to scroll it at the original size. Home and Library stage multi-band changes offscreen. Use Artists to check [grouping across track batches](docs/development/metadata-coverage.md#local-follow-up-after-live-browsing) and [late FLAC tags](docs/development/052-flac-tags.md). Run `cargo test -p opendac-board --features player --test library_player`. Check tearing on the physical OLED since Live mirrors the source frame.

The **local v0.5.3 trial** uses `./scripts/build-dist.sh --verify --version v0.5.3`. The [private read-only RAM diagnostic](docs/development/053-probe.md) builds separately with `./scripts/player.sh build --ram-observe`. The [guarded page probe](docs/development/053-pattern.md) uses a separate private `--ram-pattern` build. The normal player leaves the candidate region unallocated. The [browser build](docs/development/053-index.md#browser-playback-follow-up) applies link-time optimization only to WebAssembly. Build the [simulator index trial](docs/development/053-index.md) with `./scripts/player.sh build --mount-index` and open the ELF from `./scripts/player.sh path --mount-index`. Browse Artists or Albums after the first scan. [Hardware qualification](docs/development/053-qualification.md) is still open.

To check the [player screens](#player-screens), open the emulator in `target/dist/` with its bundled player. During playback, [turn faster for larger volume steps](docs/development/052-volume.md), click to pause or resume, then hold the wheel to browse and [wait five seconds](docs/development/052-idle.md). Two [segmented meters](docs/development/052-meters.md) beside the artist show left and right before volume adjustment. Run `cargo test -p opendac --lib display::parity` for the [study frames](docs/development/052-review.md#frame-comparisons) and `cargo test -p opendac-board --test flac_decode` for [FLAC LPC orders through 32](docs/development/052-lpc.md). [OLED transfers](docs/panel-bus.md) skip unchanged bands. Test with `cargo test --release -p opendac-sim --test nano_endurance -- --ignored` after `./scripts/player.sh build`. Select a [long title](docs/development/music.md) and leave it focused for 750 ms to see pixel scrolling. Run `cargo test -p opendac --lib marquee` for timing and clipping. While opening a folder, [SD feedback](docs/development/music.md#waiting-for-storage) stays in the heading. Test it with `cargo test -p opendac --lib display::reading`. Open a folder and hold Back to try the [protected parent and idle prefetch](docs/development/052-cache.md). Physical feel and battery use still need evaluation.

Hold the wheel for five seconds to enter [standby](docs/development/052-standby.md), then release it and click to wake. The shorter Back action can occur first. Playback stays stopped after wake. Battery cutoff and power consumption remain unverified.

Reproduce the [v0.5.1 album walk and OLED comparison](docs/verification/interface-v051.md) with the linked player. The [v0.5.3 gallery](#player-screens) uses a virtual SD card with four tagged 16-bit FLAC files. The older `./scripts/readme.sh` captures a simulator without mounted music.

See [engineering checks and coverage](docs/verification/quality.md) for the measured gaps, local commands and on-demand GitHub report.
