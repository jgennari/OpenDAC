# Nano bench deployment and recovery

> **Offline qualification in v0.3.0.** Use [the pinned bench verifier](#optional-offline-hardware-qualification) for Loader and hardware replay checks. The `scripts/deploy.sh` commands below document the v0.2.7 installer and its rollback procedures.

The v0.2.7 [codec-output IRQ player](firmware/native-player-build.md) defaults to `menu192-native` (192 KiB) for the identified hardware bench. Bench commands use exact saved candidates and linked ELFs. The Virtual Nano `menu152-player` download is for emulator use.

For hardware qualification, preserve the original slot backups, golden Live candidate and ELF, pinned baseline player pair, Loader references, and exact source and destination readbacks. These local inputs live outside the source tree. Before running a pinned transition, verify that the expected device and saved primary agree with the full readback. The deployment suite exercises the checks offline using simulated flash. [Saved recovery evidence](recovery.md) · [Saved monitor verification](history/diagnostic-deploy.md)

The native hardware deployment path uses the exact candidate and ELF from the dedicated native build. Its checks cover the single RX segment, linked memory layout, each pinned NandBoot2 replay, live identity, startup and playback replay. For a chained change, the stored readbacks must account for each step from the pinned baseline. Retain the rollback files and the original stock secondary. Local fixture replay verifies the handoff up to Reset. Recovery after an early crash or interrupted update still requires independent physical evidence.

## Optional offline hardware qualification

Run the verifier on the exact unstripped `menu192-native` ELF you intend to qualify. It reads the pinned v0.2.7 tooling from the sibling `../EchoLab` repository at commit `df1593618091516e51ef7fc995c5499cdf129357`. Each invocation extracts the needed files to a private temporary checkout under this worktree’s `target/`. Loader fixtures and the installed-reference backup pointer default to `../EchoLab/target` and are read in place. Set `BENCH_TOOLS_SOURCE` and `BENCH_DATA_DIR` for other existing local locations.

```sh
./scripts/bench-verify.sh loader --elf "$elf"
./scripts/bench-verify.sh replay --elf "$elf" --receipt "$staging/firmware/opendac-native.replay.json"
```

The Loader check verifies the pinned installed slot and replays every saved `ref/NANO_*.img.raw` against the stock backup and the supplied ELF up to Reset. The replay command requires the standard route 2 build. It runs the idle output profile, IRQ restart, unmute fault and stuck output checks in parallel with up to four workers. All four must pass before it writes a private receipt. Keep the receipt with its matching ELF and local bundle manifest.

The optional verifier needs Python 3.12 or later with `pyelftools==0.32` and `unicorn==2.1.4`. It can use the existing sibling bench venv or an interpreter selected with `PYTHON`. The receipt run also uses `flac`, `ffmpeg` and Rust’s `llvm-tools-preview`. Exit 77 means prerequisites were unavailable. A rejected input or failure in a replay exits with an error. Both checks run offline using saved files and simulated devices.

## Pinned hardware IRQ preflight

Use the `opendac-native.candidate` and matching unstripped ELF from the [hardware build](firmware/native-player-build.md), with their reviewed SHA-256 values. `rollback_readbacks` is the original saved baseline-to-monitor directory. `readbacks` is the latest verified readback directory for the source primary. Use its full primary digest, which must agree with `target/deploy/verified-primary`, and the seal of the reviewed chain. The offline preflight replays the exact staged ELF without opening USB.

```sh
./scripts/deploy.sh check-native-player --output-irq \
    --candidate "$candidate" --elf "$elf" \
    --candidate-sha256 "$candidate_sha256" --elf-sha256 "$elf_sha256" \
    --readbacks "$readbacks" --rollback-readbacks "$rollback_readbacks" \
    --primary-sha256 "$primary_sha256" --source-chain-sha256 "$source_chain_sha256"
```

For the saved spike transition, `target/deploy/slots-lugc2aqg/` holds the RX192 receipt and full readbacks. The RX152 predecessor is `target/deploy/slots-16hs2pmz/`. Offline chain verification accepted the saved RX192 receipt back to the original rollback directory `target/deploy/slots-0lwwr5_f/` and reproduced the destination seal `27d6e099dfe210c2328064a6c6b9d2cad194116dd7fc141e087d037f4ada4ed9`. Preserve the receipt bytes and parent paths because the chain seal includes both. Use current verified readbacks and a matching reviewed seal for each new transition.

Only the designated bench operator runs the physical install. Start from the verified source on the expected USB port, with the jack empty.

```sh
./scripts/deploy.sh install-native-player --output-irq \
    --candidate "$candidate" --elf "$elf" \
    --candidate-sha256 "$candidate_sha256" --elf-sha256 "$elf_sha256" \
    --readbacks "$readbacks" --rollback-readbacks "$rollback_readbacks" \
    --primary-sha256 "$primary_sha256" --source-chain-sha256 "$source_chain_sha256" \
    --location-id "$location_id" --registry-id "$registry_id"
```

The installer repeats preflight under the deployment lock, checks source Live identity and profile, and verifies the full primary and stock secondary before writing. After the primary write, require full readbacks matching the candidate and the original secondary. After Loader reset, record Player Home `584c2f94`, DAC ID `43 13 10`, audio availability, idle native status and RX192 proof `8db6112e / 2d164975 / b6a03dc5`. Keep the new receipt, chain seal, readbacks and health report together.

### Reuse local hardware replays

The historical v0.2.7 installer accepts `--reuse-hardware-replay` for the standard `install-native-player --output-irq` path. It checks the private receipt and successful check entries in the manifest under its own checkout’s `target/dist`, including the exact staged ELF, replay sources and tool identities. On a mismatch it reruns the shared checks. The installer in sibling `main` looks in sibling `main`’s bundle. The [optional verifier](#optional-offline-hardware-qualification) produces the same receipt format for a v0.3.0 ELF in the caller’s staging directory.

### Native output on boot

The standard IRQ build selects codec IRQ route 2 at idle boot with the headphone stage down until Play. NTC1 reports the selected route and NTV1 reports transport and cleanup state. The boot replay checks both replies, modeled muted startup and absence of audio MMIO after startup through Loader handoff. Physical headphone rail state and output voltage require bench measurements.

Deployment checks the source route against its receipt and the destination route against the selected build. For a standard `--output-irq` destination, expect route 2. An archived native receipt without `output_route` implies route 1. Preserve its bytes and chain seal. Before entering Loader from an earlier native or private bench image whose receipt expects route 1, return to Player Home and restore digital-only selection. For a source whose receipt expects route 2, leave route 2 selected. A clean terminal report is accepted for the source. Active, quarantined or failed-cleanup states block deployment.

The standard volume curve runs from code 145 at 1% to code 0 at 100%, with mute at zero. Muted hardware setup uses code 120. The completed unloaded full-scale capture used the private NTG2 image. [Scope results](verification/measure-tone.md#unloaded-full-scale-pcm-results)

### Offline verification and private gain-sweep image

Run `./scripts/build-dist.sh --verify` to build and verify the normal distribution. Build and check the opt-in gain-sweep image with a separate Cargo target directory:

```sh
CARGO_TARGET_DIR=target/bench026/unity ./scripts/native-player.sh build --bench-gain
CARGO_TARGET_DIR=target/bench026/unity ./scripts/native-player.sh check --bench-gain
```

**Historical replay command, removed in v0.3.0.** The retired Python verifier replayed the private ELF with the bench gain scenario as shown below.

```sh
target/board-venv/bin/python -Bu board/hello/live_engine_irq_verify.py \
    target/bench026/unity/package-bench-gain/opendac-native.elf \
    --profile menu192-native --codec-irq --bench-gain
```

The private package contains `opendac-native.candidate` and `opendac-native.elf` under `target/bench026/unity/package-bench-gain/`. The `NTG2` command uses Live opcode `0x19` and accepts absolute codec codes from `61` (the private image’s 100% baseline) through `0` (0 dB). The sweep retains the 2 dB step guard, and telemetry covers live ramp codes as high as `145`. For this pair, the historical native preflight and install commands took `--bench-gain` alongside `--output-irq`. The expected boot route is 1. Keep the private pair outside `target/dist/` and public release assets. [Bench gain procedure](history/bench-gain.md)

## Roll back to the pinned RX152 player

Keep the original stock slot pair, golden Live recovery pair, pinned RX152 baseline candidate and ELF, and their provenance. The pinned native restore targets `target/v02-049f2572372e7c.candidate` and `target/v02-049f2572372e7c.elf`. These saved inputs are distinct from the RX152 IRQ predecessor and the current Virtual Nano build.

```sh
./scripts/deploy.sh check-restore-native-player \
    --candidate "$baseline_candidate" --elf "$baseline_elf" \
    --candidate-sha256 "$baseline_candidate_sha256" --elf-sha256 "$baseline_elf_sha256" \
    --readbacks "$readbacks" --rollback-readbacks "$rollback_readbacks" \
    --primary-sha256 "$primary_sha256" --source-chain-sha256 "$source_chain_sha256"
```

For an authorized physical rollback from responsive native firmware, use `restore-native-player` with the same inputs and both USB IDs. Verify the restored primary, stock secondary and RX152 postboot proof `8db6112e / 2d16e975 / 99187dc5`. `check-restore` separately validates the original backups and golden Live recovery pair offline. If Live fails, preserve the evidence and consult the Loader recovery procedure. [Recovery evidence](recovery.md)

## RX192 physical qualification

The standard v0.2.7 image from `98feb5a` replaced v0.2.6 on the HW 1.0.0 bench Nano using the matching local replay receipt. Full primary readback matched the candidate (SHA-256 `47b8c2751fce57f7fa92f20ad8b8e0350fa86ff71b8f2aa16cb1a7517f0aa922`) and the stock secondary was unchanged. After Loader reset, Player Home reported checksum `584c2f94`, DAC ID `43 13 10`, flags `2`, idle NTV1 and NTC1 route 2. The readbacks and receipts are in `target/deploy/slots-2ib1rpr4/` with chain seal `c72920740fde1996b4961503566c235165be8e91478f18886c237f2e42760536`.

Short 96 kHz “01. Here” checks covered a fresh 15% Play with no Live polling for the first 1.5 s, the 0% to 1% transition, and a same-boot restart at 1% with Live polling. Frames advanced with zero faults and underruns. Both Stops finished in phase 4 with zero cleanup errors. The operator restored 15% during the restart and returned to Player Home on route 2. Evidence covers control and firmware telemetry. Local logs are in `target/bench027/device.log` and `target/bench027/install-resume.log`. [Unmute timing](firmware/native-player-build.md#v027-unmute-timing)

On December 21, 2026, the standard v0.2.6 hardware build from `6f16541` replaced the private gain-sweep image on the HW 1.0.0 bench Nano. The installer replayed the extended 172,033-frame wheel, limit, mute and pause/resume fixture from `215f213` against the same ELF. Full readback matched the candidate (SHA-256 `2d381effb4648474e806621e6c3ee642aa57a0dc1dd0c9383ea54d6bcb7bc72c`) and the stock secondary was unchanged. After Loader reset, Player Home reported checksum `584c2f94`, DAC ID `43 13 10`, flags `2`, idle NTV1 and NTC1 route 2 without a route command. The jack was empty. Local receipts, health report and readbacks are in `target/deploy/slots-i3ccfw68/` with chain seal `cf556f415f257ba249c220d8fae7517d4c9889bb5c59e589b04990f0aef93bbd`. The [unloaded scope measurements](verification/measure-tone.md#unloaded-full-scale-pcm-results) used the earlier private image.

The isolated spike on HW 1.0.0 verified the primary write, unchanged stock secondary, USB-powered return to Live and a no-write software-requested Loader round trip. Its evidence is tied to the archived RX192 candidate. For each later run record the unit and Loader identity, ELF and candidate or installed-primary digests, the readback and receipt directory, the power and USB conditions, and the observed proof and result. [Isolated RX192 evidence](firmware/firmware-size.md#isolated-rx192-irq-spike)

On December 20, 2026, the device operator checked the saved RX192 chain and Live proof, then ran two short codec IRQ plays of “Here” at 96 kHz on the existing image with USB connected and the jack empty. Firmware reported 38,880 and 25,920 completed source frames at Stop, zero faults, zero underflows and clean timed shutdown in both runs. The second Play started in the same boot. The operator returned to Player Home in digital-only mode with the RX192 proof intact. The run used no flash writes. Local evidence is in `target/v025/device/preflight.log` and `target/v025/device/play.log`.

Battery-only cold boot and independent button entry to Loader are still pending for RX192. Sustained playback through EOF, independent wire timing, audible and electrical behavior, and recovery after an early crash or interrupted write require their own evidence. [Physical playback gates](firmware/audio-engine.md#remaining-qualification) · [Recovery gates](recovery.md#evidence-needed-to-revisit-the-decision)

## Historical integrated player verification

Pass the reviewed candidate and its matching unstripped ELF, together with the expected SHA-256 of each. Use the full `after-0.bin` and `after-26624.bin` from the most recent verified bench readback directory. The offline command checks the primary against `verified-primary`, the secondary and both original backups against the stock digest, and the golden Live recovery image against its matching ELF. The player check verifies Live USB descriptors and the canonical `menu152-player` slot against the exact staged ELF, audits its linked memory layout, and replays the local pinned NandBoot2 fixtures and the WAV, FLAC, MP3 and USB personality tests. It reads local files and stages temporary copies. The recorded slots describe a prior readback.

```sh
./scripts/deploy.sh check-menu152-player \
    --candidate "$candidate" --elf "$elf" \
    --candidate-sha256 "$candidate_sha256" --elf-sha256 "$elf_sha256" \
    --readbacks "$readbacks"
```

This saved baseline install command applies to the original HW 1.0.0 bench. Confirm the unit and keep the jack empty. Use the known primary digest and USB location and registry entry IDs from the single expected Live session. The install uses the existing executable at `target/release/echolab-sim` and repeats offline verification while holding the deployment lock.

```sh
./scripts/deploy.sh install-player \
    --candidate "$candidate" --elf "$elf" \
    --candidate-sha256 "$candidate_sha256" --elf-sha256 "$elf_sha256" \
    --readbacks "$readbacks" --primary-sha256 "$primary_sha256" \
    --location-id "$location_id" --registry-id "$registry_id"
```

Append `--expect-audio-lockout` only when the verified `menu96-flac` or `menu152-player` primary is in the observed post-underflow state. This requires flags exactly zero, DAC ID `43 13 10` and the corresponding RX96 or RX152 proof. The ordinary install requires the audio capability bit and the size proof for the saved primary's profile. Loader entry and return must remain on the original port with a new enumeration. The full primary preimage must match the explicit digest and the full secondary must match stock before the primary update.

After reboot, the installer expects Player Home checksum `584c2f94`, DAC ID `43 13 10`, the audio capability bit and the three player proof values `8db6112e`, `2d16e975` and `99187dc5`. Playback stays idle. Run the short playback test as a separate bench action and record the result with the slot readbacks. If boot verification fails, preserve the readbacks and follow the existing Loader recovery path. The offline evidence and startup checks leave cold boot, physical playback and recovery after an early crash for separate qualification. [Recovery evidence](recovery.md)

**Historical probe, removed in v0.3.0.** The retired Python/HID player probe required explicit `--allow-playback` for the unloaded FLAC check. For the four-row Library it accepted `--saved-screen PATH` with a raw 512-byte Files frame from the running build showing the known FLAC fixture at the cursor; the default reference was the earlier single-entry frame. It waited for a full or complete Files index and matched the saved frame before Play and again after Back. A digital Stop required advancing PCM, zero stream faults and continued audio availability. A clean timed Stop passed and was logged separately from confirmed completion. `--require-pdn-done` selected strict diagnostics. [Earlier retest](firmware/player-stop.md#physical-files-retest-on-hw-100) · [Endurance procedure](history/shutdown-v02.md#player-endurance) · [Library navigation](development/music.md#library-navigation)

> The remaining sections record earlier hardware runs. Their configurations and build commands are retired.

## HW 1.0.0 run on December 16, 2026

The first restore replaced the instrumented P primary with the muted menu from [the stream trial](history/menu.md#hw-100-stream-result). Full post-write readback matched the expected primary and untouched stock secondary. Live health returned at 1,708 ms uptime. A subsequent install rebuilt the same 26,644-byte ARM payload, received the HID Loader acknowledgement and verified both full slots. It skipped the identical write and returned to Live at 1,439 ms uptime. Independent HID readback reported zero inputs, frame revision 1, flags 0, DAC ID 43 13 10 and PRE/ON/RUN/END 00/00/00/00.

This validates the primary write from physical Loader and an automatic Live round trip with an unchanged image. Neither run tested recovery after a partial write or continuous audio alongside USB. The new register adapter and codec shutdown executor have offline tests only.

## USB-controlled muted run

The historical `live-sustain` firmware added a bounded stereo stream to the Live menu. Its Unicorn check covered a full run and an interrupted stream.

The test requires advancing frame counts during the run, 144,000 queued stereo frames at completion, and four clear receiver samples. The wire format used a dedicated Start token. The existing Live health command still reads the initial 100 ms startup result. Use the muted command's own result to assess the subsequent run.

The early Stop check used one HID session to read a complete frame during playback and verify the 480-frame fade.

The original desktop client could request Stop and wait for cleanup. A fault latches until reboot. The hardware keeps the headphone stage powered down and playback ends on its own even if the host disconnects.

### HW 1.0.0 sustained run

The Mac requested Loader from Live and deployed primary SHA-256 `3afd5033b566e38bd32837ccd3a52dcf726b3bd5ec92b3bf9a002ea2f4944cdb` (28,092 bytes RX). Full secondary readback matched stock. The initial Live health check reported 1,654 ms uptime. Three complete runs each reported 144,000 frames, error zero and four clear receiver samples. Two early stops ended at 7,946 and 7,898 frames after requests at 7,466 and 7,418 respectively. The complete 512-byte framebuffer read during each run matched the initial checksum 29c66f8a. The jack was left empty. This verifies bounded muted playback and USB service on this unit. No analog signal was measured.

## Muted stereo volume check

The optional `live-gain` feature retains the 100 ms startup check. Each later muted Start verifies the DAC identity, powered-down state and manual mutes. It writes distinct digital volume codes to B and A (0x84 and 0x80), verifies both, then writes and verifies 0x78 on each. After each pair the firmware checks PCM control 0xAB and power 0xFE. Error 37 indicates a readback mismatch. The injected channel A mismatch in emulation terminates before TX starts. A fault requires a reboot, and failed transfers can leave partial settings. All test values are at or below the reset volume. [CS43131 §§7.5.3–7.5.5](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=128)

On HW 1.0.0 the 28,264-byte RX image produced primary SHA-256 `a8b28eb90941a74a0e6c6df9a73414c5f85aad3a20d3f44564aa38e47b4e46d9`. Readback matched this image and the untouched stock secondary. The early stop faded from frame 8,410 through 8,890. A second Start completed all 144,000 frames with zero error and four clear receiver samples. Both runs must pass every gain check to reach TX. The result establishes digital register control only. [Analog evidence and remaining checks](verification/analog-evidence.md)

## Buffered qualification

The test ran on the dedicated muted image. The test requires a BUF1 reply before sending Start. It runs one early Stop and one full three-second proof with Live input and mirror load. It prints terminal status and [metrics](firmware/stream.md#reading-buf1). The mirror updates after teardown, so the startup screen checksum need not persist. A failed run requires investigation and a fresh boot.

### Muted Bench waveform matrix

This checks the MAT1 selector before Start, then exercises early Stop and full completion for each plan under USB input and mirror traffic. It compares a hash of the queued words against the native renderer, including the Stop envelope. The [matrix results](firmware/stream.md#muted-bench-waveform-matrix) describe the coverage and remaining limits. Installing the diagnostic alone never starts the matrix. Use the editor restoration procedure above when done.

### Muted live edits and pause

Each pass runs a pause, paused edit and resume to completion, then a second run with Stop while paused. The host replays accepted actions at their reported producer positions and compares the final hash, silence count and output length. See [EDT1 and results](firmware/stream.md#muted-live-edits-and-pause). Restore the verified editor using the procedure above.

### Read-only DMA handoff

Use the [pinned diagnostic and exact restore procedure](history/diagnostic-deploy.md) for a verified integrated player. The monitor captures the [Core B handoff](firmware/cal-handoff.md) and DMA state before menu setup. It skips audio and leaves scratch RAM untouched. Home is `08f4a2f9` for the CAL-capable build. DAC ID is absent and the RX64 RAM proof is zero.

The host queries immutable boot snapshots. Repeated reads check consistency within the same boot. Preserve both before and after slot readbacks and restore the exact preimage. Review any enabled channel, interrupt, event or unreadable domain before considering a transfer.
