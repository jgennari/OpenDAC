# Codec shutdown and restart in v0.2

## v0.2 decision

Accept a clean timed Stop for normal player and Live tool operation on HW 1.0.0. Keep the distinction between timed and confirmed shutdown in telemetry. A missing `PDN_DONE` alone does not block v0.2. This is a board-specific compatibility decision. Cirrus describes a completion handshake, and the cause of the missing indication remains unknown. Retain the strict diagnostic and all fault lockouts. Reopen the firmware investigation if a reproducible restart failure, electrical anomaly, new trace, vendor guidance or erratum changes the evidence.

Electrical qualification remains separate. A clean digital Stop cannot establish internal power state, idle consumption or safe headphone output. See the [driver comparisons and datasheet references](cs43131-research.md).

## Strict diagnostic history

On the HW 1.0.0 Nano, the strict amplifier diagnostic read back the headphone power-down request (`0xB6`) immediately and again after two 101-sample windows. Neither window observed `PDN_DONE`. The retained recovery record reported Status 1 first, last and bitwise OR all `0x10` (XTAL ready), Status 2 zero and receiver cleanup code 26. The firmware skipped the ASP power-down write (`0xF6`) and latched 179 (`51 | 0x80`, timeout with cleanup unconfirmed). Code 26 follows from withholding the receiver transitions and can occur with successful I²C transfers. The same signature recurred after scope bursts with verified unmute and remute. A quiet jack and a retained request do not establish internal amplifier power-down. [Physical amplifier trials](rail-bench.md#sixth-physical-amplifier-run)

## Firmware behavior

- **Strict diagnostic and emergency recovery.** With the output muted, firmware clears the sticky status baseline, verifies the `0xB6` request, and waits for fresh `PDN_DONE`. On a normal timeout, recovery keeps the original `0xB6` request and polls again so it can observe a late completion without discarding it or reissuing the request. Clock errors or status-transfer failures prevent confirmation. If ASP shutdown remains unconfirmed, receiver cleanup skips the pad and clock-source changes and the `0xFE` write. Mask and mute cleanup and GPIO release are still attempted.
- **Live tools and local Music.** After the 150 ms nominal minimum mute guard and verified `0xB6`, firmware services silent TX for a further 100 ms nominal minimum at the guarded 48 MHz handoff. Status 1 must be exactly `0x11` (completion and XTAL ready) or `0x10` (timed fallback). Both cases also require Status 2 zero, mute `0xAB`, a fresh `0xB6` readback, verified `0xF6` and successful cleanup. Music exposes the selected timed path in PCM1 alongside the codec error, so a timed flag alone cannot indicate success. [Live bench policy](bench.md#experimental-timed-shutdown)
- **Restart.** The next Play can enter the normal guarded startup after successful teardown. A playback or cleanup fault clears audio readiness for the running firmware and subsequent Play requests are blocked. Reconnecting a client does not clear that latch. A reboot can establish a fresh software session, as in the one-shot scope trials, while the physical fault condition may recur. [Scope repeat observations](rail-bench.md#two-second-scope-trial)

The strict, isolated [codec model](../board/src/codec/shutdown.rs) is separate from the firmware path. It latches a fault if the 101-sample window expires. The model now rechecks both manual mute bits after fresh completion and before writing ASP power-down. The transfer test injects a dropped mute bit at this point and checks that the operation ends before any ASP power write. Firmware already performs a post-wait mute readback on its timed path.

## Offline replay

The lifecycle regression uses the linked Cortex-M3 `live-menu` image and an in-memory codec, I²S, GPIO and Live protocol model. It checks a timed Stop, a second startup on the same emulated CPU, a Stop with `PDN_DONE`, and a faulted Stop with unexpected Status 1 and no fresh completion in recovery. It then checks that two further Play requests leave audio unavailable and issue no codec startup transactions. The existing transcript checks count delay instructions and verify transaction order, register values and TX restoration. The emulator scripts each cycle’s codec responses, so the restart check exercises retained firmware state and the full startup transaction sequence.

Use a linked `live-menu` Thumb ELF built with the regular RX64 profile and a Python interpreter with Unicorn and pyelftools.

```sh
python -B board/hello/live_lifecycle_verify.py /path/to/menu
```

The replay passed with the 65,536-byte RX64 image. The 157 board unit tests and both codec-cycle tests passed. Compared with the pre-change baseline, the codec-only changes produced byte-identical loadable RX segments in both `live-menu` (65,536 bytes) and `live-player` (155,648 bytes).

## Player endurance

The [Virtual Nano endurance tests](../sim/tests/nano_endurance.rs) use the linked player on one emulated board for 100 WAV starts and manual Stops. The DAC model suppresses the completion bit across codec resets and counts the affected transitions. Each cycle must produce both signal polarities, return to the same file and stay quiet between runs. A separate test requires silent TX while paused, resumed signal, and a timed Stop. The suite also exercises mixed FLAC → WAV → MP3 playback through EOF with both completion behaviors, and card removal during playback followed by reinsertion and a new Play. These are digital checks. The player CI job already runs this suite.

```sh
cargo test --offline --locked --release -p echolab-sim --test nano_endurance -- --ignored --nocapture
PYTHONPATH=scripts python3 -B -m unittest test_player_probe
```

The physical probe accepts PCM1 shutdown 0 (confirmed) or 1 (timed) only after a successful digital Stop. Each cycle requires advancing frames, the expected input count and track, restored selection, empty queue, clear recovery bytes, no stream fault, DAC identity and continued audio readiness. A shutdown during active playback remains a failure. The optional `--require-pdn-done` makes a timed result fail the diagnostic. The probe defaults to one short cycle with explicit `--allow-playback`. Use `--cycles 100` for the supervised endurance run and `--selected-track` if the fixture is already highlighted in Files. For the four-row Library, pass the matching reference with `--saved-screen PATH`. A failure ends the run without a restart. [Physical probe](../scripts/player_probe.py) · [Bench procedure](deploy.md#hw-100-integrated-player)

## Hardware evidence still needed

For the electrical record, use an unloaded instrumented board and capture both channels before playback, through Stop, during idle and at the next start. Save the raw DC-coupled traces, peak positive and negative excursions, settled DC per channel, time to settle, and the instrument settings and noise floor. Record the supply point, voltage and current over a matched idle interval before and after playback, with charging and USB state held constant. Report mean power from simultaneous voltage and current samples. A USB input measurement includes board and charging loads. Keep codec rail conclusions separate. Compare with an equivalent stock run and the [board evidence](analog-evidence.md). Record unexpected resets, stuck audio or abnormal output as failures.

The Nano has previously completed timed teardown and started subsequent digital playback on earlier builds. Frame counts and register telemetry establish software progress. The remaining check is a synchronized capture spanning a timed Stop and its next startup on the same unit. It needs both jack channels (transients and residual DC), codec I²C (mask, baseline, power writes and status), physical PCM and system clocks, RESET and the external VCP_FILT+ and VCP_FILT− ramps relative to VP. Rail mapping, sequencing and output isolation through a bus fault, reset or hang remain open. The stock USB-exit record sampled a different shutdown sequence and did not establish elapsed time or a fresh completion event. A vendor explanation of when `PDN_DONE` asserts in external VCP_FILT mode would help distinguish absent completion from an event the software never observed. The existing scope-only evidence cannot qualify loaded playback or a safe, unattended restart. [Rail measurements still needed](board-evidence.md) · [Stock exit capture](usb-capture.md#timing-and-pdn_done)
