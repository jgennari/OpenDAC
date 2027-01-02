# OpenDAC changelog

## Unreleased

- Settings and Equalizer now share an executable window during playback. Both screens come from the complete 11 MiB player image. No separate files or settings migration are needed. If a screen fails validation, press Back to leave it. See the [development and qualification record](docs/development/130-playback.md).
- Signal Tools now loads its [signal generators](docs/development/120-dynamic.md) from the installed player image when playback starts. Install the complete 11 MiB player. No separate module files are needed. Music retains its full PCM buffer.
- Rebalanced the Nano player’s executable banks to free resident space for future playback work. Virtual Nano continues to load earlier player images.
- Firmware size reports now compare the main image, extension and both decoder copies with v1.0.1. Each region shows physical space and available growth separately.
- Developers can [test on-demand executable modules in Virtual Nano](experiments/slot-overlay/README.md). The standard player continues to load its companion at boot.

## v1.0.1

- Fresh OpenDAC installations start with the wheel on the right and buttons below. Existing preferences keep the wheel on the left. To change sides, choose **Settings → Display → Wheel position** and click to confirm.
- Virtual Nano starts wheel-right. Press **R** to rotate the entire device if an older image appears upside down. Desktop and browser remember the position separately for each firmware image.
- Virtual Nano can run compatible local RKnanoFW `.IMG` files on desktop and web. Import a file to add it to the selector. Only OpenDAC is supplied. Third-party support is experimental and limited to emulation.
- The browser responds to small trackpad movements and keeps the page still while scrolling over the wheel.
- The website adds a Features grid and moves **Install on Nano** to the header. Outside desktop Chrome, hover over or focus the disabled button to see the browser requirement.

## v1.0.0

OpenDAC 1.0 keeps the v0.7.4 player behavior, including ten-band EQ under **Settings → Equalizer**. Existing music and presets need no conversion.

- Download `opendac-player-v1.0.0.bin` for Virtual Nano and Echo Nano HW 1.0.0. The direct download, player ZIP and OpenDAC.io use the same 11 MiB image. Use the matching desktop release or import the file in your browser.
- Choose **Install on Nano** at [OpenDAC.io](https://opendac.io/) in desktop Chrome or Edge for a guided first install on HW 1.0.0 with recognized stock SW 1.6.0. Keep the original backup. Restore requires a matching release or recognized interrupted write. The browser flow has been tested with a simulated USB Loader only. [Read the installation guide](https://github.com/jgennari/OpenDAC/blob/v1.0.0/docs/deploy.md#website-first-install-and-restore).
- The file is a primary application slot for a compatible Loader. Physical installation is experimental. Earlier ODP1 downloads remain emulator-only. Electrical output under load, battery behavior and recovery from early boot failures remain open.
- Follow [milestones](https://github.com/jgennari/OpenDAC/milestones) for planned work, [issues](https://github.com/jgennari/OpenDAC/issues) for specific changes and test results, and [discussions](https://github.com/jgennari/OpenDAC/discussions) for ideas and support.

## v0.7.4

- Open **Settings → Equalizer** just above Rebuild Library. The four original Home cards are back in order — Player, Tools, USB and Settings.
- Hold the wheel from the EQ overview to return to the Equalizer card in Settings. Saved profiles and preferences need no conversion.

## v0.7.3

### Ten-band parametric EQ

- Open **Home → Sound** during local playback to choose a preset, edit a band from the list or response graph, and compare the result with the dry signal. EQ starts off. Choose **Enable + Apply** to turn it on.
- Import text profiles from the `/EQ` folder on SD or internal storage. Save edits as a user preset to keep them.
- EQ works at 44.1, 48, 88.2 and 96 kHz. USB DAC and signal tools bypass it. If playback falls behind, **SKIP** means filtering has stopped and safety attenuation remains in effect. If **CLIP** appears, lower the preamp.

### Player and emulator

- Improved menu responsiveness during playback and fixed a crash during same-rate gapless track changes.
- Update Virtual Nano to v0.7.3 before opening the new player download. The ODP1 file now includes a larger companion module carrying both the decoder and additional player code. Existing music libraries need no conversion.

The player download is for emulators only. Digital playback was tested on a development Nano. Analog output measurements and qualification with a healthy display remain open.

## v0.7.1

### Player and emulator

- Reduced firmware space used by library indexing, metadata handling and USB transfers. The measured split build leaves 40,652 bytes available on Core A above the existing reserve.
- Virtual Nano can load the split player ELF and the public emulator-only `opendac-player-TAG.bin`. The download keeps its filename and now contains a 16-byte ODP1 header, 224 KiB of Core A RX and up to 48 KiB of Core B decoder payload. Supported historical raw images still import.

### Developer tools

- Pinned the MP3 compiler and stabilized firmware builds across macOS and Linux. The pinned toolchain produced identical bytes on both hosts for the pre-split baseline.
- Player `build`, `check`, `path` and `bench-check` now use the split layout by default. `--split` is a compatibility alias, and `--bench-gain` also builds split. The unified output has been retired. The build checks the shared layout and saves CAL symbols in the sibling `cal.elf`. The player checks the decoder before starting Core B.
- On a development Nano, both codecs reached their expected frame counts before and after a forced battery restart. The damaged display blocked normal shutdown. Cold boot and analog output remain unverified.

Update Virtual Nano before opening the v0.7.1 player download. Existing music libraries need no conversion.

## v0.7.0

### USB audio

- Fixed a USB DAC queue overflow when you press Play to exit while the computer is still streaming.
- USB Control now reports packet counts, queue depth, drift corrections and underruns from the most recent USB DAC session.

### Developer tools

- The qualification CLI adds USB DAC, dual-volume USB File and desktop playback checks. File writes require an explicit SD trial size. The desktop suite records callback timing and control response on macOS, Windows and Linux.
- A macOS test tool sends a quiet stereo signal directly to the selected Echo Nano DAC without changing the system output.
- The macOS USB File check now detects delayed volumes and cleans up its temporary SD file on FAT32 after verifying the readback.

No migration is required. The public player binary remains for Virtual Nano only.

## v0.6.0

### Live tuning and playback

- Live Sine Tone, Notes and waveform tuning now switch multi-page frequency changes onto the OLED in one update. The player samples the wheel during signal generation to catch short turns.
- Fixed a WAV playback interruption while navigating Settings in Virtual Nano. The player gives SD reads more time between display updates below 88.2 kHz.
- On one Echo Nano HW 1.0.0, the operator confirmed smooth sine tuning with one step per click. Digital checks covered battery playback, mixed-rate albums, exact 96 kHz FLAC completion and restart after SD removal.

### Storage and diagnostics

- The read-only USB File probe can return to Control after SD removal once the host ejects internal storage and pending transfers finish. Writable File sessions still require normal eject. Internal writes remain single-sector.
- USB Control now reports catalog RAM ownership and separate counts for idle and forced settings saves.
- Generate quiet test tracks with the [SD fixture generator](https://github.com/jgennari/OpenDAC/blob/v0.6.0/docs/development/060-fixtures.md) using Node.js and FFmpeg. Virtual Nano tests cover delayed card detection, interrupted settings writes, DMA faults, missed audio deadlines and recovery.

The [Nano results](https://github.com/jgennari/OpenDAC/blob/v0.6.0/docs/verification/v060-controls.md) cover private bench builds. The final [WAV timing change](https://github.com/jgennari/OpenDAC/blob/v0.6.0/docs/development/060-settingsaudio.md) and [USB code size reduction](https://github.com/jgennari/OpenDAC/blob/v0.6.0/docs/development/060-sizecode.md) were checked in Virtual Nano. No migration is needed. The public player download remains for emulator use only. Electrical and multi-card qualification are still pending.

## v0.5.15

### Nano player diagnostics

- Run `./scripts/qualify.sh --device nano --suite player` from a source checkout to record a supervised USB Control session. Replay the saved trace offline and review sampled playback, faults and stack watermarks in private Markdown and JSON reports.
- The player now reports decoder and SD timing, software audio reserve and terminal deadline misses when available. Older firmware can still be sampled without those counters.
- Compare Pause, Resume, track switch and Stop timing with the linked Virtual Nano benchmark.

On one Echo Nano HW 1.0.0, the pre-release build `3823b6d` credited all 18,350,080 frames of a 96 kHz FLAC track. See the [digital bench report](https://github.com/jgennari/OpenDAC/blob/v0.5.15/docs/verification/v0515-nano.md) for test conditions and remaining hardware checks.

No migration is needed for emulator users. Custom firmware toolchains need a bitcode-aware archiver and a Clang version compatible with Rust’s linker for MP3 link-time optimization. The public player download remains for emulator use only.

## v0.5.14

### Menu navigation and readability

- Home, Tools and Settings now stop at the first and last items when you turn the wheel or press Previous or Next.
- The battery icon stays visible while you browse the library, use a signal tool, edit settings or open USB screens.
- Long Settings titles show more letters before scrolling. The Auto Power Off editor now shows its full heading.
- In **Player → Files**, SD Card and Internal Storage use the same rounded highlight as Artists and Albums.

No migration is needed for emulator users. Custom firmware toolchains need a bitcode-aware archiver and a Clang version compatible with Rust’s linker for MP3 link-time optimization. The public player download is for emulator use only.

## v0.5.13

### Gapless playback and smoother menus

- Play queued FLAC, WAV and MP3 tracks without a gap when their output sample rates match. Changing the output rate still restarts playback.
- Menus redraw faster during playback and while paused. Settings updates avoid screen tearing, and the Rebuild Library title scrolls at full size.

### USB transfers and restart

- USB File mode now supports High-Speed USB and faster reads from SD cards and internal storage. On one Nano and SDXC card, four-bit SD doubled median reads of the same files from 2.19 to 4.42 MB/s. Write speeds varied.
- Eject both drives to return to USB Control automatically. Manual exit remains available if the host omits an eject.
- To restart after shutdown while USB power is connected, release the wheel and hold it again for three seconds.

Virtual Nano verified gapless transitions. Physical gapless playback, USB restart and analog output remain unverified. The public player download is for emulator use only.

## v0.5.12

### Settings survive a reboot

- Nano firmware remembers volume, Vol Limit, Screen Timeout, Auto Power Off and Auto Advance on internal storage. No SD card or manual migration is required.
- Choose **Settings → Startup Volume**. **Safe** defaults to the last level capped at 15%. **Last Used** restores the previous level, including mute. **Fixed** uses the percentage you choose under **Fixed Volume**. Vol Limit caps every mode. Last Used and Fixed can start loud.
- Stop playback and allow two seconds to save, or use normal shutdown. Abrupt power loss can discard pending changes. The hidden `OPENDAC.CFG` file requires a supported writable internal FAT32 volume.

Cold boots were tested in Virtual Nano. Desktop and web emulators still start without internal storage. The public player download remains for emulator use only.

## v0.5.11

### Faster music browsing

- Artists and Albums share a 128 KiB in-memory catalog. Files still opens folders directly. Larger libraries fall back to paged browsing.
- On supported writable FAT32 SD cards, the first scan creates a hidden 128 KiB `OPENDAC.IDX` file. On later boots, the player can load it from Home and check for changed files in the background. No manual migration is needed.
- Choose **Settings → Rebuild Library** to force a fresh scan, especially after editing tags without changing file sizes or timestamps.

The emulator’s virtual SD card is read-only. It builds the in-memory catalog again each session. The public player download remains for emulator use only.

## v0.5.9

### Power and playback

- Hold the wheel for three seconds to shut down. Release during the countdown to cancel. This replaces Sleep and the five-second standby gesture. A click still wakes a timed-out display.
- The screen defaults to Always On. Auto Power Off defaults to five minutes of inactivity on battery while paused or stopped. Playback, active signal generation and USB power suspend the timer.
- Sustained low battery readings now request shutdown. Eject shared drives before leaving USB File mode. USB power defers experimental battery cutoff until unplugged.

### Settings and battery display

- The battery shows a lightning bolt whenever USB is connected, even at full charge. On battery, it shows up to four bars.
- Timeout and Auto Power Off use scrolling lists. The highlight follows the wheel and the checkmark shows the saved value. Click to save or hold for Back to discard.
- Removed the Power page, editing hints and Back hints on empty folders and card errors. USB modes remain on Home.

## v0.5.8

### Battery and power

- Home, Library and Now Playing show battery status. Open **Settings → Power** for the estimated percentage, charging animation and full indicator. A low battery warning appears on Now Playing.
- The estimate uses factory thresholds. USB power can cause FULL to appear early. Battery capacity and charging current still need independent measurement. Virtual Nano starts at a simulated 86% and does not drain over time.

### Files and playback

- On Nano hardware, **Player → Files** lets you choose SD Card or Internal Storage. Switching sources stops playback. Virtual Nano continues to use its virtual SD card.
- **USB → File** shares both recognized volumes for reading and writing. With cards larger than 64 GiB, allow 24 seconds plus host mount time for internal storage. Eject both disks on the computer before leaving File mode.
- Music continues while you browse Settings. In Virtual Nano, hold the wheel or Return for Sleep and Shut Down, or hold L for Loader. The physical wheel still requests standby after five seconds. Shutdown leaves the power rails on.

### Upgrading

Update the emulator and player together. The player image grew from 192 to 224 KiB. Open OpenDAC.io or load the extracted v0.5.8 player in the matching desktop emulator. Use the original release tools for archived slots. The public player binary is for emulation only.

## v0.5.7

### Player

- Clicking an artist or album restores the list heading while the SD card loads the next screen. The BACK bars disappear on release.
- The MP3 decoder now calculates short-block windows from existing band boundaries. This freed 480 bytes in the local build compared with the start of this release cycle. The player download remains 192 KiB.

### Developer tools

- Local distribution builds and CI compare code, constants and estimated feature sizes with v0.5.6. The local report is in `target/dist/firmware/player-size.json`.
- Linked simulator tests now cover playback and USB buffer handoffs, worker startup failures and RAM preservation during recovery.

### Upgrading

Open OpenDAC.io or load the extracted v0.5.7 player `.bin` in the desktop emulator. No library conversion is needed. The public player is for emulator use only. Physical RAM ownership and analog output remain unverified.

## v0.5.6

### USB DAC errors

- The OLED now shows the available cause, guidance and error code. Hold the wheel to exit any error. Click to retry only when CLICK RETRY appears.
- If USB audio packets stop while the stream is still open, E90 offers retry after the output shuts down cleanly. Click to wait for audio or restart playback on the host. A lost connection prompts you to check the USB cable.

### Playback

- When buffered audio runs low during 88.2 or 96 kHz FLAC playback, the player hands complete audio blocks to DMA sooner. This reduces the risk of a fault 24 stop. A repeat test on the affected physical Nano is still pending.
- Drawing the progress bar takes less time, helping WAV, MP3 and FLAC playback continue through screen updates.

### Web emulator

- The firmware and SD controls are centered below the simulator and stack on narrower screens.

### Upgrading

Open OpenDAC.io or load the extracted v0.5.6 player `.bin` in the desktop emulator. No library conversion is needed. The public player is for emulator use only. Screen comparisons and USB playback recovery were tested in simulation. Physical OLED, host compatibility and analog output remain unverified.

## v0.5.5

### USB DAC volume and meters

- Turn the wheel to adjust volume while waiting for audio or streaming. USB DAC shares the player's volume, wheel direction, acceleration and Volume Limit. Gain changes ramp during playback.
- After playback stops, a partial volume turn no longer cancels the first menu step in the opposite direction.
- The OLED shows separate left and right input meters with peak hold. They measure the incoming signal before volume adjustment. Hold the wheel to return to USB Control.

### Browser playback

- The Virtual Nano runs common FLAC decoding loops faster, giving Chromium more time to keep the audio queue filled during 96 kHz playback. Performance still depends on your computer and browser load.

### Upgrading

Open OpenDAC.io or load the extracted v0.5.5 player `.bin` in the updated desktop emulator. No library conversion is needed. The public player is for the emulator only. USB DAC streaming was tested with simulated USB input and digital output. Physical host compatibility and analog output remain unverified.

## v0.5.4

### Browse artists and albums

- Artists and Albums now keep each group together across pages. Albums with the same title by different artists stay separate. Opening a group finds tracks from across the card.
- Large libraries may need a full scan for an uncached group page. Hold the wheel to cancel, or choose Files to browse folders directly.
- The player reads MP3 tags beyond the first sector, including Unicode text. When tags are missing, it can use artist and album folders and the filename. Your files stay unchanged.

### Wheel and display

- Now Playing reverses the volume direction. In the desktop emulator, press ↑ to raise volume and ↓ to lower it. Menu scrolling and volume acceleration are unchanged.
- All ten bars fill before the 550 ms hold action. The activity pulse keeps moving when the heading changes to READING SD.

### Upgrading

Open OpenDAC.io or load the extracted v0.5.4 player `.bin` in the desktop emulator. No library conversion is needed. The public image is for Virtual Nano only.

Developers can use `./scripts/player.sh build` for the unified player. The experimental mount index and RAM probe builds have been retired. Rebuild before running the current memory checker on an older checkout's output.

## v0.5.3

### Browse your SD card

- Open **Player → Files** to follow the card's folder structure, including folders nested more than eight levels deep. Audio files appear alongside subfolders. Choose **Artists** or **Albums** to browse by tags instead.
- Recent listings stay cached while the card is mounted. During slower reads, the current screen stays visible and Back cancels the request.
- The selection jumps directly to the next row. Long menu labels and song titles scroll smoothly, and tracks show their number when available in the tags.

### Playback and controls

- In Now Playing, click the wheel to pause or resume and hold it to go Back. On the Nano, hold the side Play button to stop. While music plays, five seconds of inactivity in the library returns you to Now Playing.
- Turn the wheel quickly for larger volume changes or slowly for fine adjustments. Separate left and right meters show the signal before volume adjustment.
- Music remembers volume and mute between tracks and through sleep or standby. Restarting the player restores 15% volume.
- Hold the wheel for five seconds from any screen to enter standby. Keep holding through Back, then release and click to wake. Eject the SD volume before leaving USB File mode.
- More FLAC tracks play without conversion, including files that use linear prediction up to order 32.

### Upgrading

Open OpenDAC.io for the updated player or extract the v0.5.3 player ZIP and load the `.bin` in the desktop emulator. The public image is for the Virtual Nano only. Keep your existing music folders and tags.

## v0.5.1

### Keep your place while browsing

- Player → Folders opens the SD card directly. The three-row list keeps its parent visible, slides one row at a time and highlights the selection. A separate play or pause mark follows the current song, moving to the heading when you scroll away.
- Long titles show both ends before panning once. The display folds common Latin accents and distinguishes more duplicate titles.
- Now Playing shows the artist or folder, playback state and format. Turn the wheel to see the volume, limit and MAX or MUTE feedback while both clocks remain visible.
- Click to browse. Press Play in the browser to return to the queued song without restarting it. With the display asleep, Play wakes and pauses running audio. When paused or silent the first input only wakes the display.
- Hold the wheel to preview the action before it takes effect at 550 ms. Turn while pressing to cancel. Sine Tone labels the wheel and rocker, and USB File explains when to eject on the host.
- After card removal, reinsert the card and click to remount. Select a track to restart. Failed tracks keep their titles and offer skip or exit.

### Updating

Use the matching v0.5.1 emulator and player for the new controls. Scripts that opened the SD source from Folders can drop one Select. The public 192 KiB player image remains for emulator use only.

## v0.5.0

### Unified single-binary firmware

- OpenDAC now builds a single 192 KiB Cortex-M3 IRQ player binary used identically by both the emulator (desktop and OpenDAC.io WebAssembly) and Echo Nano HW 1.0.0. The separate "virtual firmware" profile and 152 KiB vs. 192 KiB split have been retired.
- `opendac-thumb` implements real Cortex-M3 `WFI` (`0xbf30`) sleep and wake along with cycle-preserving loop/delay fusion. `opendac-sim` adds host-side spin-loop fast-forwarding for Core A and Core B, retiring the paravirtual `0x5001_0ff0` (`virtual_wait`) and `0x5001_0ff4` (`PANEL_SHIFT`) registers.
- Desktop and browser emulators now run the exact unmodified player binary with real bit-banged GPIO0 OLED I²C and full hardware playback behavior, including adaptive high-rate SD read-ahead, volume ramp pacing, and the prefill gate.

### Developer and migration notes

- The emulator now expects the unified 192 KiB player binary and no longer imports older 152 KiB release images.
- Build commands are unified: use `./scripts/player.sh build` to link the player, `./scripts/player.sh check` to audit memory bounds and run linked simulator replays, and `./scripts/player.sh path` to print the ELF path. Optional `--bench-gain` remains available for private unloaded scope runs.
- Public releases ship the raw `opendac-player-<version>.bin` RX image for emulator use only. Flashable 11 MiB `.candidate` slot images remain private pending electrical, battery/power, and crash-recovery qualification on physical hardware.

## v0.4.0

### Playback and recovery

- Music, Live Signal Tools, USB DAC and USB File now share one session owner. If the player cannot confirm that the previous session released its resources, it blocks further sessions until reset.
- USB Control can request an orderly shutdown. The player stops audio, releases storage and blanks the OLED. You can still poll shutdown status. Power stays on and restarting requires a reset.
- After a fault, the player attempts to stop audio and mute the codec. USB Control can read and clear the last Core A crash report after a warm restart if SRAM survives. A decoder panic signals Core A to stop playback.

### Developer changes

- Both firmware profiles use the IRQ player. Use `./scripts/player.sh virtual build` for Virtual Nano. The bare `player` feature remains available for host rendering.
- CI and local builds check free space before the final firmware page and record observed stack peaks during simulated playback. Install `rustup component add llvm-tools` for the new panic audit in `./scripts/build-dist.sh --verify`.

The public player remains a 152 KiB Virtual Nano image. Fault handling and shutdown were tested in simulation. Physical reset retention and analog mute remain unverified.

## v0.3.4

### Playback

- The player now reads ahead in an 8 KiB circular buffer and holds more decoded audio at full 24-bit precision.
- On the private Echo Nano build, 88.2 and 96 kHz playback gives slow SD reads extra time and waits for buffered audio before raising volume. Mute and volume reductions remain immediate.
- Live Signal Tools spend less time servicing audio during volume changes. Interrupted codec transfers now finish the current byte before emergency mute.
- Back finishes refreshing the library screen after playback stops.

### Library clarity

- In **Files**, **Albums** and **Artists**, tracks with the same title in the current catalog window now show a short filename or folder before the title. A number distinguishes matching hints. Sorting and playback order stay the same.
- Music labels now display `&` and skip unsupported characters without leaving gaps or adding extra scrolling. A question mark appears only when it’s in the label. Labels with no visible characters show `UNTITLED`.
- Public Virtual Nano player ZIPs now extract with readable files on macOS, so the desktop emulator can open the extracted firmware.
- OpenDAC.io loads the update automatically. On desktop, extract and open `opendac-player-v0.3.4.bin` in Virtual Nano.

## v0.3.3

### OpenDAC.io

- The homepage introduces the Echo Nano firmware and links directly to the GitHub repository.
- Firmware and virtual SD controls are always visible below the emulator. Use **Import…** to load a local build or choose a version and select **Run**.
- Open **Keyboard controls** at the bottom right of the emulator for shortcuts. The slimmer frame gives the player more room on small screens.

## v0.3.2

### Live Signal Tools

- Open **Tools** in Virtual Nano to play a continuous tone, note, waveform or stereo check. Turn the wheel to edit the signal while it plays. Noise, sweeps and Bench Test still finish after 2, 10 and 30 seconds respectively.
- **Play** (Space) now pauses and resumes a tool. Use **Back** (Esc) to stop. During playback, the rocker keys (`[` and `]`) adjust volume within the player’s volume limit.
- Tools now use the same audio engine as Music. OpenDAC.io loads the new player automatically. On desktop, extract and open `opendac-player-v0.3.2.bin` to get the new controls.

### Releases

- GitHub Releases now include the changes listed here for the tagged version.

## v0.3.1

### Desktop emulator

- The former Live Device controls are now under **Target → Connected Device**. Use them to mirror the Nano display and send wheel and button input over USB.

### Developer tools

- Build the Virtual Nano and hardware players with a shared Rust build tool. Use `./scripts/player.sh virtual build` or `./scripts/player.sh hardware build --elf-only`. Player names no longer encode memory limits.
- Verify player archives, replay saved Loaders and check hardware playback recordings in Rust. These checks no longer require Python or Unicorn.
- Find build, verification and recovery instructions in the reorganized documentation.

## v0.3.0

### Dual-core Virtual Nano

- The desktop emulator and OpenDAC.io now run both Nano cores. One core manages playback while the other decodes tracks from the virtual SD card.
- Audio processing runs independently of screen refresh. Both emulators buffer stereo output so drawing the display no longer sets the playback pace.
- New playback checks cover audio continuity, pause, restart and the end of a track. The release checks also verify that the previous player still loads.

## v0.2.5

### Download names

- Desktop archives now use `opendac-simulator-<platform>-<version>`. The player archive is `opendac-player-v0.2.5.zip`. Update download scripts that match the older `OpenDAC-` filenames.
- Extract `opendac-player-v0.2.5.bin` to load this version in Virtual Nano. The public player stays at 152 KiB. The larger hardware build is separate and private.

## v0.2.4

### Now Playing

- Track titles use the full top row of the display. Long titles scroll after a short delay.
- The display shows the detected audio format, including bit depth for FLAC and PCM bitrate for WAV. Animated bars indicate playback and switch to a pause symbol when paused.
- Elapsed time, track duration, progress and brief volume feedback remain visible on the compact display.

## v0.2.3

### Playback and firmware cleanup

- Fixed a stack overrun found when Virtual Nano played tracks across folders. Automated checks now replay this scenario on the built player.
- The virtual and hardware players now share the code that draws the menu and Library screens. Retired 29 diagnostic build configurations while preserving support for existing emulator imports.
