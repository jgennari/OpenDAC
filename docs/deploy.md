# Nano development loop on macOS

The standard development install boots to Home. Run on the original bench Mac with headphones and speakers disconnected. Select Simulator in the app to release HID. Leave controls alone through the health check. The muted startup proof runs before USB starts. A successful startup sets the audio capability bit and leaves playback idle. [Home screen](bench.md#direct-playback)

| Command | Behavior |
| --- | --- |
| `./scripts/deploy.sh` | Offline build, ARM emulation, packaging and validation. No USB access. |
| `./scripts/deploy.sh check-restore` | Offline check of the saved, hardware-tested Live pair and stock backups. |
| `./scripts/deploy.sh restore` | One-time physical Loader entry from the stock P probe. Accepts only the captured P or known-good Live primary. |
| `./scripts/deploy.sh install` | Build, emulate, request Loader over Live, verify slots, update changed primary chunks, return to Live and validate boot. |
| `./scripts/deploy.sh recover` | In Loader, replace a recognized last verified development primary with the known-good Live image. |
| `target/debug/echolab-sim --live-health` | Read one JSON snapshot with increasing uptime, DAC ID, status flags and framebuffer checksum. |

The deployment script is local to this bench. It depends on the original untracked `target/usb` environment, hash-pinned live_bench.py and reference.py, backup-path and both original stock slot files. It also uses target/board-venv, target/ref, the saved live-stream-33532ee2b0ea74ee.candidate and its matching menu ELF. Preserve these before cleaning Cargo output. Build prerequisites are in [the menu notes](menu.md). Run `target/usb/env/bin/python -B scripts/test_deploy.py` for in-memory flash and enumeration tests.

Each operation checks the USB location and re-enumeration identity. A missing acknowledgement does not trigger a duplicate reboot command. In Loader, the script checks the chip and geometry, reads the full stock secondary and verifies the primary preimage before writing. It skips identical images. For changes it invalidates the primary header, writes the body, publishes the header last and verifies both slots again. Readbacks and health reports go to `target/deploy/slots-*`. The verified-primary record tracks the last readback, even if boot fails.

The reset path accepts Live after either of two Loader resets. The menu requires DAC ID 43 13 10 and the Home checksum. The saved recovery image uses the older RX proof checksum 29c66f8a. A button press can change the frame and fail that check. Check Live health before retrying. A hung application may require physical Loader entry. A partial write or unknown primary stops automated recovery. Keep the snapshots and inspect them before further writes. The program never targets the secondary slot.

## 64 KiB images

Use `./scripts/deploy.sh check` and `./scripts/deploy.sh install`. Both select `live-menu`. The installer checks one RX segment, vectors, canonical slot layout, Home and all three [size proof values](firmware-size.md#64-kib-hardware-trial). Archive `target/deploy/menu64.elf` and `menu64.candidate` alongside the readbacks before running another check. For a read-only check use `target/debug/echolab-sim --live-size`.

Both commands refresh the signed local `target/release/OpenDAC.app` during the offline menu check. The app stays in that location when the temporary firmware build directory is removed. The default command and `check` complete without opening USB. `install` proceeds with the device update only after the offline checks pass. [Native release refresh](../sim/README.md#local-release-refresh)

## HW 1.0.0 integrated player

Pass the reviewed candidate and its matching unstripped ELF, together with the expected SHA-256 of each. Use the full `after-0.bin` and `after-26624.bin` from the most recent verified bench readback directory. The offline command checks the primary against `verified-primary`, the secondary and both original backups against the stock digest, and the golden Live recovery image against its matching ELF. The player check verifies Live USB descriptors and the canonical `menu152-player` slot against the exact staged ELF, audits its linked memory layout, and replays the local pinned NandBoot2 fixtures and the WAV, FLAC, MP3 and USB personality tests. It reads local files and stages temporary copies. The recorded slots describe a prior readback.

```sh
./scripts/deploy.sh check-menu152-player \
    --candidate "$candidate" --elf "$elf" \
    --candidate-sha256 "$candidate_sha256" --elf-sha256 "$elf_sha256" \
    --readbacks "$readbacks"
```

The explicit install command is for the original HW 1.0.0 bench. Confirm the unit and keep the jack empty. Use the known primary digest and USB location and registry entry IDs from the single expected Live session. The install uses the existing executable at `target/release/echolab-sim` and repeats offline verification while holding the deployment lock.

```sh
./scripts/deploy.sh install-player \
    --candidate "$candidate" --elf "$elf" \
    --candidate-sha256 "$candidate_sha256" --elf-sha256 "$elf_sha256" \
    --readbacks "$readbacks" --primary-sha256 "$primary_sha256" \
    --location-id "$location_id" --registry-id "$registry_id"
```

Append `--expect-audio-lockout` only when the verified `menu96-flac` or `menu152-player` primary is in the observed post-underflow state. This requires flags exactly zero, DAC ID `43 13 10` and the corresponding RX96 or RX152 proof. The ordinary install requires the audio capability bit and the size proof for the saved primary's profile. Loader entry and return must remain on the original port with a new enumeration. The full primary preimage must match the explicit digest and the full secondary must match stock before the primary update.

After reboot, the installer expects Player Home checksum `584c2f94`, DAC ID `43 13 10`, the audio capability bit and the three player proof values `8db6112e`, `2d16e975` and `99187dc5`. Playback stays idle. Run the short playback test as a separate bench action and record the result with the slot readbacks. If boot verification fails, preserve the readbacks and follow the existing Loader recovery path. The offline evidence and startup checks leave cold boot, physical playback and recovery after an early crash for separate qualification. [Recovery evidence](recovery.md)

For the [unloaded FLAC retest](player-stop.md#physical-files-retest-on-hw-100), `scripts/player_probe.py` requires Python hidapi, the local reference bitmap and explicit `--allow-playback`. It waits for a full or complete Files index and records IDX1 before sending one Play. A digital Stop requires a restored selection, advancing PCM, zero stream faults and continued audio availability. A clean timed Stop passes and is logged separately from confirmed completion. Use `--require-pdn-done` for strict diagnostics. See the [bounded endurance procedure](shutdown-v02.md#player-endurance).

> **Historical procedures below.** Diagnostic profiles remain available for offline checks. Their old install and exercise commands have been retired. Use the commands above for the Nano. Restore and recovery remain separate emergency operations.

## HW 1.0.0 run on December 16, 2026

The first restore replaced the instrumented P primary with the muted menu from [the stream trial](menu.md#hw-100-stream-result). Full post-write readback matched the expected primary and untouched stock secondary. Live health returned at 1,708 ms uptime. A subsequent install rebuilt the same 26,644-byte ARM payload, received the HID Loader acknowledgement and verified both full slots. It skipped the identical write and returned to Live at 1,439 ms uptime. Independent HID readback reported zero inputs, frame revision 1, flags 0, DAC ID 43 13 10 and PRE/ON/RUN/END 00/00/00/00.

This validates the primary write from physical Loader and an automatic Live round trip with an unchanged image. Neither run tested recovery after a partial write or continuous audio alongside USB. The new register adapter and codec shutdown executor have offline tests only.

## USB-controlled muted run

The optional `live-sustain` firmware adds a bounded stereo stream to the Live menu. Leave the jack empty. Close other HID clients. The first command checks the ARM build, including a full stream and an interrupted stream in Unicorn. The second repeats verification and installs from Live.

```sh
./scripts/deploy.sh check-sustain
./scripts/deploy.sh install-sustain
target/debug/echolab-sim --live-muted-test
```

The test requires advancing frame counts during the run, 144,000 queued stereo frames at completion, and four clear receiver samples. The [wire format](../src/live/muted.rs) uses a dedicated Start token. The existing Live health command still reads the initial 100 ms startup result. Use the muted command's own result to assess the subsequent run.

To test an early Stop, use a single HID session so the checker owns both commands. This opt-in test reads a complete frame while PCM is active and checks the 480-frame stop fade.

```sh
ECHOLAB_LIVE_RX=1 ECHOLAB_LIVE_STOP=1 cargo test --offline --locked -p echolab-sim --test live_device -- --ignored --nocapture
```

If the original client has exited, `target/debug/echolab-sim --live-muted-stop` asks the device to stop and waits for cleanup. A fault latches until reboot. The hardware keeps the headphone stage powered down and playback ends on its own even if the host disconnects.

`install-sustain` now runs both the early Stop and full-length checks after validating the new boot. Run `./scripts/deploy.sh test-sustain` to repeat just the two hardware checks without a flash or reboot. Keep the startup frame visible for the checks. Read the results in the printed directory under `target/deploy`.

### HW 1.0.0 sustained run

The Mac requested Loader from Live and deployed primary SHA-256 `3afd5033b566e38bd32837ccd3a52dcf726b3bd5ec92b3bf9a002ea2f4944cdb` (28,092 bytes RX). Full secondary readback matched stock. The initial Live health check reported 1,654 ms uptime. Three complete runs each reported 144,000 frames, error zero and four clear receiver samples. Two early stops ended at 7,946 and 7,898 frames after requests at 7,466 and 7,418 respectively. The complete 512-byte framebuffer read during each run matched the initial checksum 29c66f8a. The jack was left empty. This verifies bounded muted playback and USB service on this unit. No analog signal was measured.

## Muted stereo volume check

Use `./scripts/deploy.sh check-gain` for the offline build and emulation, or `./scripts/deploy.sh install-gain` for the checked Live update and both hardware runs. On that image, `./scripts/deploy.sh test-sustain` repeats both runs without flashing. The startup screen must still be visible over Live. Keep the jack empty.

The optional `live-gain` feature retains the 100 ms startup check. Each later muted Start verifies the DAC identity, powered-down state and manual mutes. It writes distinct digital volume codes to B and A (0x84 and 0x80), verifies both, then writes and verifies 0x78 on each. After each pair the firmware checks PCM control 0xAB and power 0xFE. Error 37 indicates a readback mismatch. The injected channel A mismatch in emulation terminates before TX starts. A fault requires a reboot, and failed transfers can leave partial settings. All test values are at or below the reset volume. [CS43131 §§7.5.3–7.5.5](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=128)

On HW 1.0.0 the 28,264-byte RX image produced primary SHA-256 `a8b28eb90941a74a0e6c6df9a73414c5f85aad3a20d3f44564aa38e47b4e46d9`. Readback matched this image and the untouched stock secondary. The early stop faded from frame 8,410 through 8,890. A second Start completed all 144,000 frames with zero error and four clear receiver samples. Both runs must pass every gain check to reach TX. The result establishes digital register control only. [Analog evidence and remaining checks](analog-evidence.md)

## Buffered qualification

Use `./scripts/live-size.sh --buffer` for the Thumb and Loader replays or `./scripts/deploy.sh check-buffer64` to include offline packaging. The explicit `./scripts/deploy.sh install-buffer64` installs the muted qualification profile, checks the boot screen and RX64 proof, and leaves playback idle. This temporarily replaces the the previous editor editor. Keep the desktop in Simulator mode. Verify the device and keep headphones disconnected.

Run the following separately on the dedicated muted image. The test requires a BUF1 reply before sending Start. It runs one early Stop and one full three-second proof with Live input and mirror load. It prints terminal status and [metrics](stream.md#reading-buf1). The mirror updates after teardown, so the startup screen checksum need not persist. A failed run requires investigation and a fresh boot.

```sh
ECHOLAB_LIVE_BUFFER=1 cargo test --locked --offline -p echolab-sim --test live_device -- --ignored --nocapture nano_live_round_trip --exact
```

Save the ELF and candidate alongside the readbacks before packaging a different menu64 variant. Use `./scripts/deploy.sh install` to build and install the local editor again. Leave output disarmed.

### Muted Bench waveform matrix

Use `./scripts/live-size.sh --matrix` to replay both fixed plans against the native renderer, or `./scripts/deploy.sh check-matrix64` to include packaging. The separate hardware command `./scripts/deploy.sh install-matrix64` replaces the editor with the muted matrix profile. Keep the desktop in Simulator mode until all HID checks are complete.

```sh
ECHOLAB_LIVE_MATRIX=1 cargo test --locked --offline -p echolab-sim --test live_device -- --ignored --nocapture nano_live_round_trip --exact
```

This checks the MAT1 selector before Start, then exercises early Stop and full completion for each plan under USB input and mirror traffic. It compares a hash of the queued words against the native renderer, including the Stop envelope. The [matrix results](stream.md#muted-bench-waveform-matrix) describe the coverage and remaining limits. Installing the diagnostic alone never starts the matrix. Use the editor restoration procedure above when done.

### Muted live edits and pause

Use `./scripts/live-size.sh --edit` for replay or `./scripts/deploy.sh check-edit64` for replay and packaging. Save the verified editor ELF and candidate before packaging. With the desktop in Simulator mode, `./scripts/deploy.sh install-edit64` installs a separate muted diagnostic. Check the Live startup and RX64 results before running the bounded test.

```sh
ECHOLAB_LIVE_EDIT=1 cargo test --offline --locked -p echolab-sim --test live_device -- --ignored --nocapture nano_live_round_trip --exact
```

Each pass runs a pause, paused edit and resume to completion, then a second run with Stop while paused. The host replays accepted actions at their reported producer positions and compares the final hash, silence count and output length. See [EDT1 and results](stream.md#muted-live-edits-and-pause). Restore the verified editor using the procedure above.

### Read-only DMA handoff

Save the verified editor pair before packaging. Use `./scripts/live-size.sh --dma` for isolated Thumb replay and `./scripts/deploy.sh check-dma64` for packaging. The explicit `install-dma64` mode replaces the primary through the usual Loader pipeline. Keep the desktop in Simulator during the trial. It captures one immutable [handoff observation](dma-audit.md#usb-loader-handoff) before initializing the menu, skips audio and leaves scratch RAM untouched. The headless Live mirror starts at the home menu (`f0e1df0b`), DAC ID is absent and RX64 reports the normal high-page checksum and code with RAM zero. Zero means untested in this profile only.

Run `target/debug/echolab-sim --live-dma` to read the saved observation. Repeat reads within a boot check consistency. They cannot sample later device activity. The installer compares two reports and records raw data and findings in the readback directory's `health.json`. Review any enabled channel, interrupt, status or unreadable domain before considering a transfer. Restore the verified editor afterward and check the ordinary RX64 RAM result again.
