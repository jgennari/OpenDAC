# OpenDAC

OpenDAC is Rust firmware for the **FiiO SNOWSKY Echo Nano**. The Nano uses a [Rockchip RK NanoD](https://rockchip.fr/RKNanoD%20datasheet%20V1.8.pdf) processor and a [Cirrus Logic CS43131](https://www.cirrus.com/products/cs43131) DAC with an integrated headphone amplifier. Play music from a microSD card, generate test tones, or use the Nano as a USB DAC. You can run the firmware in your browser and contribute without owning the hardware.

[![Virtual Nano with the wheel on the right and buttons below](docs/simulator/emulator.png)](https://opendac.io/)

**[Try OpenDAC](https://opendac.io/) · [Download the emulator](https://github.com/jgennari/OpenDAC/releases/latest) · [Fork the repo](https://github.com/jgennari/OpenDAC/fork) · [Contribute](#contribute) · [Build and test](#build-and-test)**

[Player screens](#player-screens) · [Local playback EQ](#local-playback-eq) · [Hardware interface guide](docs/simulator/interface.md) · [Design study comparisons](docs/development/052-review.md#frame-comparisons)

[Milestones](https://github.com/jgennari/OpenDAC/milestones) · [Issues](https://github.com/jgennari/OpenDAC/issues) · [Discussions](https://github.com/jgennari/OpenDAC/discussions) · [Live Signal Tools](docs/firmware/live-tools.md) · [Explore the signals](docs/development/audio.md) · [See the hardware results](#on-the-nano)

For an **experimental first install**, open [OpenDAC.io](https://opendac.io/) in desktop Chrome and choose **Install on Nano**. Read the [backup and restore guide](docs/deploy.md#website-first-install-and-restore) first. The installer supports recognized stock SW 1.6.0 on HW 1.0.0. Browser tests use a simulated Loader. A failed write can leave the Nano unusable.

## Player screens

Fresh installations start with the wheel on the right and buttons below. Existing preferences keep the wheel on the left. To change sides, open **Settings → Display → Wheel position**, turn to **Left** or **Right**, then click the wheel and turn the Nano over end to end. Hold the wheel to cancel an edit.

In [Virtual Nano](sim/README.md#controls), press **R** to rotate the case and OLED together. Desktop and browser remember the case orientation separately for each firmware image. Press **R** once if an older image starts upside down. See the [orientation checks](docs/simulator/interface.md#wheel-position) for build and test commands.

Browse folders under **Player → Files** or find music by artist and album. On Nano hardware, click **Files** to choose **SD Card** or **Internal Storage**, then click the chosen source to browse it. Internal Storage can be selected with no SD card inserted. Switching sources stops the current stream and remounts the chosen volume. The desktop and web emulators open the SD card directly. Linked tests can also attach a virtual eMMC. Play WAV, FLAC and MP3 files. The same rounded highlight follows the wheel in the storage selector, artist and album lists, and track lists. The play icon marks the track you hear.

| ![Player highlighted on Home](docs/simulator/screens/v053/home.png) | ![Albums selected in the library](docs/simulator/screens/v053/albums.png) | ![Midnight Train selected in Late Trains](docs/simulator/screens/v053/tracks.png) |
|:---:|:---:|:---:|
| Home | Library | Track list |

| ![Joy Bell, stereo meters and the FLAC 16 timeline](docs/simulator/screens/v053/playing.png) | ![Volume at 25% with playback time still visible](docs/simulator/screens/v053/volume.png) | ![Midnight Train playing while the next track is highlighted](docs/simulator/screens/v053/browsing.png) |
|:---:|:---:|:---:|
| Now Playing | Volume | Browsing during playback |

With **Auto Advance** enabled, adjacent tracks in the captured queue play gaplessly when their output rates match. This includes transitions between FLAC, 48 kHz stereo PCM16 WAV and MP3. Lower-rate MP3s converted to 48 kHz can join a 48 kHz queue. Accurate MP3 trimming depends on encoder delay and padding metadata. A rate change restarts the output. Build with `./scripts/player.sh build` and run the [Virtual Nano gapless tests](sim/README.md#gapless-firmware-regression). The [Nano digital check](docs/verification/v073-peq.md) covered a same-rate 44.1 kHz FLAC transition.

On a USB-powered Nano, release the wheel after shutdown, then press and hold it again for three seconds to restart. Removing USB cancels the hold. This experimental gesture is pending simulator and hardware verification. Build with `./scripts/player.sh build` and check the timing logic with `cargo test -p opendac-board --test cutoff`. See [shutdown behavior](docs/firmware/power.md).

Click the wheel to pause or resume, turn it to change volume (↑ raises it and ↓ lowers it in the desktop emulator), and hold it to browse. Playback continues while you browse the library or open Settings from Home. Press Play while browsing the library, select the active track, or use Back from Home to reopen Now Playing. On the Nano, hold the side Play button to stop, including in Settings. See [Virtual Nano wheel holds](sim/README.md#virtual-nano-wheel-holds) for the v0.5.9 firmware’s shutdown countdown and the emulator’s Loader shortcut.

On the Nano, **Settings → Startup Volume** offers **Safe** (the last level up to 15%, the default), **Last Used** (including mute), or **Fixed** (set **Fixed Volume** from 0% to 100%). Vol Limit applies to all three. Last Used and Fixed can start loud. The player saves volume, limit, startup choices, screen timeout, auto power off and auto advance on internal storage without an SD card. Stop playback and allow two seconds for a save, or use normal shutdown. [Build, reboot test and storage limits](docs/development/0512-settings.md)

### Battery and USB power

Hold the wheel for **three seconds** to shut down. Release during the countdown to cancel. Eject shared drives first. USB power defers cutoff until unplugged. Wait five seconds, then hold the wheel for three seconds to power on. See [Nano shutdown](docs/development/059-power.md) for replay commands and hardware limits.

On Home, Tools and Settings, the wheel and Previous/Next buttons stop at the first and last items. Pause on a long Settings title to see it scroll.

The screen defaults to **Always On**. The two timer lists highlight the cursor and check the saved value. Under [Settings](docs/development/059-settings.md), turn to preview, click to save or hold for Back to discard. **Auto Power Off** defaults to five minutes of inactivity on battery when paused or stopped. USB power, File or DAC mode, playback and active signal generation suspend it. USB modes remain on Home.

The [battery badge](docs/development/059-badge.md) stays in the upper right across menus, tools and playback. It shows up to four bars on battery. An unknown reading shows a question mark. The bolt stays visible whenever USB is connected, even at full charge.

On battery, 21 consecutive fresh low readings request [shutdown](docs/development/059-power.md#low-battery). USB attachment, recovery or stale data clears the count. The factory threshold is provisional.

Build and replay with `./scripts/build-dist.sh --verify`. Run `cargo test --offline --locked -p opendac battery` for focused host checks. See the [OLED comparisons](docs/development/058-ui.md), [shared ADC replay](docs/development/058-adc.md) and [read-only hardware test](docs/development/058-telemetry.md).

## Local playback EQ

The ten-band EQ supports local playback at 44.1, 48, 88.2 and 96 kHz. It processes FLAC, native and resampled MP3, and 48 kHz stereo PCM16 WAV. USB DAC and signal tools bypass EQ. If playback cannot sustain all ten filters, **SKIP** indicates that filtering stopped and the player retained safety attenuation.

| ![Equalizer selected in Settings](docs/simulator/screens/v074/equalizer.png) | ![Bass Boost highlighted in Built In](docs/simulator/screens/v073/presets.png) | ![Studio 01 enabled with −5.9 dB preamp](docs/simulator/screens/v073/overview.png) |
|:---:|:---:|:---:|
| Settings → Equalizer | Built-in presets | EQ overview |

| ![First three peak filters at 65, 330 and 1250 Hz](docs/simulator/screens/v073/bands.png) | ![Band gain set to +5.0 dB](docs/simulator/screens/v073/gain.png) | ![Response curve with a band selected](docs/simulator/screens/v073/response.png) |
|:---:|:---:|:---:|
| Edit bands | Gain | Frequency response |

Open **Settings → Equalizer → Presets → Built In** and select a profile. EQ starts off on a fresh player. Scrolling leaves the sound unchanged. Choose **Enable + Apply** to hear the preset. On the overview, press Previous for the dry comparison and Next to return to the filtered sound. Select a numbered band from the list or response graph. Turn the wheel to preview a value, click to set it or hold to undo. Save the draft to keep it after leaving Equalizer.

To try the design’s six-band example, copy [STUDIO01.txt](docs/development/STUDIO01.txt) to the `/EQ` folder on Internal or SD and open Presets. It uses −5.9 dB of preamp trim for the 48 kHz reference curve. Slots 07–10 remain available. The [renderer notes](docs/development/073-peq-renderer.md) explain the timing limit and SKIP indicator. Discovery skips macOS AppleDouble sidecars whose names start with `._`.

If **CLIP** appears, lower the preamp. Even cuts can produce transient overloads. The player can retain attenuation when you disable EQ. See the [digital tests and remaining bench checks](docs/verification/v073-peq.md).

## Signal tools

Tune a sine wave, pick a note, compare waveforms, or check your stereo channels. Noise plays in two-second bursts. Music and tools share the volume limit in Settings.

| ![440 Hz sine tone with 1 Hz tuning steps](docs/simulator/screens/v053/tone.png) | ![A4 at 440 Hz](docs/simulator/screens/v053/notes.png) | ![Triangle waveform](docs/simulator/screens/v053/wave.png) |
|:---:|:---:|:---:|
| Sine Tone | Notes | Waveform |

| ![Two seconds of pink noise](docs/simulator/screens/v053/noise.png) | ![Right channel inverted](docs/simulator/screens/v053/stereo.png) | ![Screen timeout set to Always On](docs/simulator/screens/v053/settings.png) |
|:---:|:---:|:---:|
| Noise | Stereo Check | Settings |

These screenshots come from the 128 × 32 OLED framebuffer in Virtual Nano.

For faster menu redraws during playback and pause, the firmware now sends short OLED bursts. See [navigation timings and the linked firmware test](docs/development/oled-navigation.md).

## Try the emulator

**Import local firmware** with **Firmware → Import** in the browser or drop a compatible Nano `.IMG` into the desktop emulator. The website supplies only OpenDAC. Imported images run in Virtual Nano and are never offered for hardware installation. See [compatibility and tests](docs/simulator/virtual-nano.md#third-party-nano-images).

[Open Virtual Nano](https://opendac.io/) and use **Virtual SD card** below the emulator to add music. Open **Player → Files**, scroll over the wheel and click a track.

No music handy? Turn your computer volume down, open **Tools → Sine Tone** and press **Space** to start a 440 Hz tone. Press **Esc** to stop. [Keyboard controls](sim/README.md) · [Supported formats](docs/development/music.md#scanning-and-formats)

## Contribute

Browse [milestones](https://github.com/jgennari/OpenDAC/milestones) to see planned work. Use [Ideas](https://github.com/jgennari/OpenDAC/discussions/categories/ideas) for proposals and [Q&A](https://github.com/jgennari/OpenDAC/discussions/categories/q-a) for help. Once a proposal has a concrete outcome and a way to test it, open an issue and link the discussion.

Found a track that skips or a title that looks wrong? [Open an issue](https://github.com/jgennari/OpenDAC/issues/new) with the firmware version, emulator or device, steps to reproduce and what you expected. For playback bugs, include the file format and sample rate. For 96 kHz FLAC, [replay a local track](docs/verification/rollover.md#high-rate-playback-with-low-pcm-reserve) and compare every digital sample.

To send a change upstream, [fork OpenDAC](https://github.com/jgennari/OpenDAC/fork), clone your fork and create a branch. Pick a task from [open issues](https://github.com/jgennari/OpenDAC/issues) or start with a regression test. For example, try a title made entirely of spaces. Does the OLED show `UNTITLED`? Add a case alongside the [music label tests](src/ui/tests.rs).

Include tests and documentation with your change. Link the issue in your pull request. For testing, identify the build and distinguish emulator results, digital checks on the Nano and measured analog output.

Run `./scripts/check.sh` and [open a pull request](https://github.com/jgennari/OpenDAC/compare) against `jgennari/OpenDAC` on `main`. Describe what changed and how you tested it. For UI changes, include before and after screenshots.

## Build and test

For the shared parametric EQ library, see the [profiles, text import syntax and test command](docs/development/peq-profiles.md). Run `./scripts/measure-peq-thumb.sh` to check the Cortex-M3 filter against the portable implementation and measure it in the Thumb interpreter. See the [probe setup and results](docs/development/073-peq-dsp.md#isolated-thumb-feasibility).

See [Nano PEQ storage during playback](docs/development/073-peq-library.md) for preset save behavior, storage limits and the linked listener test.

See [display timeout verification](docs/development/059-timeout.md#linked-virtual-nano-check) for the linked Virtual Nano playback and wheel wake test.

### Native desktop

Install Rust 1.96.0 and the [platform dependencies](sim/README.md#native-desktop). From the repository root, start the emulator with

```sh
cargo run --locked -p opendac-sim
```

Download `opendac-player-v1.0.0.bin` from the [v1.0.0 release](https://github.com/jgennari/OpenDAC/releases/tag/v1.0.0) or extract the same file from the player ZIP. Drop it onto Virtual Nano, then drop a music folder to mount it as a virtual SD card. Supported historical raw images still import.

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

### Firmware

The [v1.3.0 development build](docs/development/130-playback.md#current-placement-and-recovery) swaps Settings and Equalizer code while music plays. Start a track, browse back to Home, open Settings, enter Equalizer and go back. See the [Nano results](docs/verification/v130-nano.md) for SD and internal playback, rollback and remaining checks. New renderers must fit the 10 KiB image limit and budget resident code, storage, stack and audio service time separately.

See the [Nano overlay bench results and browser limitation](docs/verification/v120-nano.md). The [v1.2.0 dynamic architecture guide](docs/development/120-dynamic.md) covers the two demand-loaded Signal Tools modules, their lifecycle, build and verification. Use Rust 1.96.0 with llvm-tools-preview, the Thumb target and Node 24 for the standard player. Build with `./scripts/with-mp3-toolchain.sh ./scripts/player.sh build` before linting split-player.

Read the [v1.1.0 memory planning guide](docs/development/110-kernel.md) before changing firmware placement. The standard player keeps both Core A regions resident. After building a distribution, run `./scripts/slot-overlay.sh` with Node 24 to test [runtime module loading](experiments/slot-overlay/README.md) on Virtual Nano. The experimental kernel is simulator-only. Run `./scripts/signal-overlay.sh` for the standalone [Signal Tools ABI and sample comparisons](experiments/signal-overlay/README.md).

The player builds only in the [split layout](docs/development/player-recipe.md#split-decoder). Core A has 224 KiB of resident RX and a 48 KiB RX extension. The companion module carries up to 48 KiB of separately linked Core B code before the extension. Core A uses a separate 8 KiB [foreground arena](docs/development/player-recipe.md#player-memory) after Loader handoff. The desktop emulator, OpenDAC.io and Echo Nano HW 1.0.0 use the same 11 MiB `opendac-player-TAG.bin` slot image. For historical player slots, use the corresponding release tools. See the [build map](docs/build-map.md).

Install the [cross-compiler and Rust target](docs/firmware/hardware-player-build.md), then build the player and print its path.

```sh
./scripts/player.sh build
./scripts/player.sh path
```

Open the ELF printed by `path` in the updated desktop emulator. Keep its sibling `cal.elf` for Core B (CAL) symbols. The `build`, `check`, `path` and `bench-check` commands use the split layout by default. `--split` is a compatibility alias, and the private `--bench-gain` build also uses the split layout.

Run `cargo test -p opendac --lib nano_internal_source` for the storage selector. Run `./scripts/player.sh check` for firmware verification and `./scripts/check.sh` for the host suite. See [internal storage evidence and limits](docs/development/internal-storage.md#controller-and-boundaries). Test its host bounds with `cargo test -p opendac-board emmc --lib`. Use `./scripts/build-dist.sh --verify` to build and test the full bundle. The same [player and memory layout](docs/development/player-recipe.md#player-memory) serve desktop and web. See the [Nano memory map](docs/firmware/memory-map.md) for storage, RAM and approximate feature sizes.

To match Linux CI on Apple silicon macOS or Ubuntu x86-64, use Rust 1.96.0 and `./scripts/with-mp3-toolchain.sh ./scripts/player.sh build`. The [pinned compiler](docs/development/opt-mp3.md) downloads 1.5–1.9 GB on first use. Run `./scripts/with-mp3-toolchain.sh ./scripts/build-dist.sh --verify` for the verified bundle. See [size measurements and cross-host checks](docs/development/opt-player.md). Direct builds use the local compiler and need a bitcode-aware archiver. See the [MP3 decoder size and playback results](docs/development/0515-decoder-size.md).

Run `./scripts/overlay-proof.sh` to independently link two Cortex-M3 overlays and verify that the resident loader swaps and executes them in the Thumb emulator. See the [overlay ABI and simulator measurements](experiments/overlay/README.md).

The player [shares identical RX code and constants](docs/development/player-recipe.md#identical-rx-folding); firmware must not depend on distinct function or constant addresses as identity.

After `./scripts/player.sh build`, run `./scripts/player-metrics.sh "$(./scripts/player.sh path)"` to compare code, constants and estimated feature sizes and regional budgets with v1.0.1 and replay playback in the simulator. Distribution builds save [the comparison](docs/verification/metrics.md) in `target/dist/firmware/player-size.json`. The [v0.5.7 memory investigation](docs/development/057-memory.md) covers the linked tests and RAM that still needs hardware qualification.

In Player, choose Artists or Albums to [group tracks across pages](docs/development/054-groups.md). Files opens folders directly. The [128 KiB RAM catalog](docs/development/0510-core.md) starts indexing in the background when Player mounts storage. Artists and Albums share that scan. Hold Back to leave a pending view. On writable FAT32 SD cards, [OPENDAC.IDX](docs/development/0511-library.md) restores the library after reboot while the player checks for changes. Choose **Settings → Rebuild Library** to ignore the cache and refresh metadata. Libraries that exceed capacity may still require a scan per uncached page. See the [build and latency tests](docs/development/0510-bench.md). See [MP3 tags](docs/development/054-id3.md), [missing labels](docs/development/metadata-coverage.md#v054-catalog-fallbacks) and [wheel controls](docs/development/054-controls.md) for limits and targeted tests.

Build with `./scripts/player.sh build` for [USB File testing](docs/firmware/usb-modes.md#file-transfer-timing). Select USB → File on the Nano to share the card and the recognized internal FAT32 volume for reads and writes. With a card larger than 64 GiB, allow 24 seconds before internal storage becomes available, plus host mount time. File alone negotiates [High-Speed](docs/development/0513-hs.md) on supported controllers. File groups up to [32 SD sectors](docs/development/0513-sd.md) per transaction. File, library scans and playback share [automatic SD width negotiation](docs/development/usb-width.md) at 24 MHz. One-bit cards remain supported. Internal storage has its own controller. [Internal File transfers](docs/development/internal-storage.md#file-transfers) read up to eight sectors per call on validated 24 MHz internal SD. Writes and 12 MHz reads stay at one sector. See the [dual-volume bench](docs/firmware/usb-modes.md#writable-eight-sector-reads-on-9fa3a15) for measured throughput. Read [storage timing counters](docs/development/0513-hs.md#file-storage-timing) and the [internal timing report](docs/development/usb-internal.md#control-snapshot) in Control after leaving File. See [read-only trials](docs/development/usb-internal.md#read-only-internal-trial) and the [hardware results](docs/firmware/usb-modes.md#internal-read-caps-and-return-timer-on-2f8381e) before using the experimental sector caps. Run `cargo test -p opendac-board --features player --test usb_file --test usb_personalities` for host coverage. Test [USB transfers](docs/development/scsi.md) with a backed-up card. Eject every offered disk on the host. File normally returns to the USB menu automatically after the final eject. If the display stays on Ejected, hold the wheel to exit. If the host only unmounts a volume, eject its disk too.

In [USB DAC](docs/firmware/usb-modes.md), turn the wheel to adjust the shared player volume and hold it to exit. The [OLED meters](docs/development/055-ui.md) show stereo input levels before gain. Use the [linked PCM replay](docs/development/055-audio.md) to test streaming without hardware. On a [DAC error](docs/development/056-usb-dac-errors.md), click only when CLICK RETRY appears, or hold to exit. Run `cargo test -p opendac usb_dac` for screen and input tests. The web emulator does not act as a USB audio device.

Full verification runs the [Chromium playback checks](docs/development/055-browser.md) twice against the same staged player. Compare FLAC production speed and minimum queue reserve in both logs.

The [offline NandBoot2 catalog preload experiment](docs/development/cap-loader.md) includes the replay command, required local fixtures and handoff results. The [dev Nano capacity test](docs/development/cap-hardware.md) covers the physical two-module boot and the limits of the split decoder prototype.

[Web development](sim/web/README.md) · [Build map](docs/build-map.md) · [Connected Device](sim/README.md#connected-device) · [Documentation](docs/README.md)

## Host qualification

Use Node.js 24 and run `./scripts/qualify.sh --help` from the checkout. The [host test matrix](docs/verification/v070-matrix.md) separates desktop callback timing, physical USB results and electrical measurements.

- After building the player, run `NANO_RX="$(./scripts/player.sh path)" ./scripts/qualify.sh --device desktop --suite playback` for the [desktop callback test](docs/development/070-desktop.md).
- Build the simulator with `cargo build --offline --locked -p opendac-sim`. Follow the [USB DAC procedure](docs/development/070-hostdac.md) for `./scripts/qualify.sh --device nano --suite usb-dac` with a private [DAC1](docs/development/070-dac.md) build. The [macOS test streamer](docs/development/070-stream.md) targets a specific Nano. The [linked replay](docs/development/070-replay.md) needs no hardware.
- For `./scripts/qualify.sh --device nano --suite usb-file`, supply both volume labels and existing read fixtures as shown in the [USB File procedure](docs/development/070-file.md). SD write testing is opt-in.

## On the Nano

**Physical installation is experimental.** v1.0.0 marks the software release. Loaded electrical output, battery behavior and recovery from early boot failures remain [open checks](https://github.com/jgennari/OpenDAC/milestone/2).

The v1.0.0 player is a primary application slot for the Echo Nano HW 1.0.0 Loader. It cannot be installed through the stock updater. Incorrect flashing can leave a device unusable. Read the [deployment](docs/deploy.md) and [recovery](docs/recovery.md) notes before attempting an install. Earlier ODP1 downloads are emulator-only. Keep headphones and speakers disconnected during bench tests. USB Control shutdown retains the power latch. Recovery from arbitrary boot failures remains unverified.

We’ve checked the display, controls and digital playback on Echo Nano HW 1.0.0. The [unloaded analog measurements](docs/verification/measure-tone.md#unloaded-full-scale-pcm-results) used a separate bench build.

Run `./scripts/qualify.sh --device nano --suite player` to record a supervised playback session. Start playback during capture and stop before the 30-second window ends. See [player diagnostics](docs/verification/player-qualification.md) for prerequisites, offline replay and tests. To check the missed-deadline counter without a device, run the [linked Virtual Nano regression](docs/development/060-deadline.md). It stalls foreground playback for 60 modeled milliseconds and checks the resulting underrun against USB diagnostics. See the linked tests for [recovery after starvation](docs/development/060-recovery.md), [SD removal during FLAC](docs/development/060-storage.md) and [USB File errors across volumes](docs/development/060-file.md).

To test frequency changes on the linked player, run the [OLED replay](docs/development/060-tearing.md) and [physical wheel input simulation](docs/development/060-capture.md). The first checks complete frames during retuning. The second drives the encoder pins at nine offsets during audio generation. To distinguish idle settings saves from forced writes, query the [CFG1 counters](docs/development/060-idleproof.md) before opening USB File or shutting down.

Use [CAT1](docs/development/060-catproof.md) to check catalog RAM ownership during playback. For the [read-only File removal check](docs/development/060-fileloss.md), confirm both media and both volumes are read-only before removing a backed-up card.

Generate local SD test files with the [fixture generator](docs/development/060-fixtures.md). See the [physical codec and USB results](docs/verification/v060-matrix.md), [linked core and catalog checks](docs/development/060-core.md) and [DMA simulations](docs/development/060-dma.md) for reproduction steps and hardware limits.

[Bench procedure](docs/verification/nano-bench.md) · [USB modes](docs/firmware/usb-modes.md) · [Recovery](docs/recovery.md)
