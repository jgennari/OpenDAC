# Signal Bench

For a 30-second listening test on a Mac, open [Bench Test](../sim/README.md#bench-test) in the simulator’s tool list. For bounded firmware tests, use the commands below. They support custom plans, offline simulation and explicitly armed scope output.

![Left and right sample envelopes for the five-case smoke suite](bench.png)

The snapshot plots the left channel above the right at a fixed scale across the suite. The preview command computes peak and RMS across each channel including gaps. These are digital samples destined for the I²S FIFO. Measure the jack independently. The [two scope captures](rail-bench.md#capture-a-scope-readings) came from the earlier fixed tone image.

## Fast iteration

Build once from the repository root. The first four bench commands below run locally without opening USB or playing sound. The WAV contains 48 kHz stereo signed 32-bit PCM before the codec gain. WAV and PNG exports require a new output path.

```sh
cargo build --locked -p echolab-sim
sim=target/debug/echolab-sim
"$sim" --bench list
"$sim" --bench preview @examples/bench/smoke.bench --wav target/smoke-bench.wav
"$sim" --bench simulate @examples/bench/matrix.bench
"$sim" --bench snapshot channels target/channels.png

# Deliberately exits nonzero at teardown after both plans with fault 51 and cleanup 26
"$sim" --bench simulate 'reference;noise' --shutdown-timeout
```

The CLI accepts the suite text directly or reads a UTF-8 file prefixed with `@`. Preview returns JSON with raw slot amplitudes. Simulate returns run IDs, completed frame counts and terminal status. Offline simulation uses a software loopback with no wall-clock playback delay. It models successful shutdown unless the timeout option is set. Large matrices can span several simulated sessions. Only offline simulation automatically starts a new session after a clean shutdown.

### Writing a suite

- **One case** such as `wave=sine hz=1000 route=left ms=250 attenuation=24` sets the stimulus.
- **One plan** joins cases with `+`. For example, `gap=100: route=left ms=400 + route=right ms=400` alternates channels in one 900 ms power cycle. Up to six cases share one startup, silent gaps and final teardown.
- **A matrix** expands comma-separated values into separate plans. For example, `hz=100,1000,10000 route=left,right attenuation=24,30` creates 12 plans. Separate groups with `;`. The [32-plan example](../examples/bench/matrix.bench) combines all eight presets and 24 generated cases.
- **Presets** are `reference`, `channels`, `levels`, `frequencies`, `noise`, `waves`, `sweeps` and `silence`. Use `list` to inspect their full definitions.

| Field | Values | Default |
|---|---|---|
| wave | sine, square, triangle, saw, white, pink, brown, linear, log, silence | sine |
| route | stereo, left, right, anti (inverted right) | stereo |
| hz | 20–20000 for oscillators. Sweeps cover 20 Hz to 20 kHz over the case | 1000 |
| attenuation | 18–60 dB. The codec stays at −18 dB. PCM supplies any extra attenuation | 18 |
| ms | 25–2000 per case | 250 |
| gap | 0–500 ms between adjacent cases | 0 |

Each plan is limited to 2,000 ms including gaps. The desktop validates the entire suite before sending anything and rejects more than 256 plans or 8 KiB of input. The device independently validates each plan. All signals are bounded by the reference peak of 2²⁹ per signed 32-bit slot. Each case starts with fresh phase or deterministic noise and uses 512-frame ramps.

## Live on macOS

**Only for supervised, unloaded scope tests.** Keep headphones and speakers disconnected. The analog shutdown timeout is unresolved. Open Signal Bench from Home before uploading a run. Editing presets and uploading runs require no flash writes.

Choose **Simulator** before using the CLI so only one controller owns the Nano. Check status before a run. The CLI requires `--scope-only` to start output. The dedicated screen also supports the two-step gesture below. Stop requests a fade, silence, remute and guarded shutdown.

```sh
target/debug/echolab-sim --bench status
target/debug/echolab-sim --bench run --scope-only reference
target/debug/echolab-sim --bench stop
```

### Local controls and Live

The Nano always starts at **Home** with **Signal Bench** highlighted. Press **Select** to enter the disarmed editor. Play on this Home item does nothing. Play on a generator page transfers the chosen signal into the disarmed editor. Use Live for the 128 × 32 screen while the OLED is broken. USB configuration and a successful muted startup are required to arm. Back when idle and disarmed returns to the calling page.

- **Wheel** adjusts the selected field. The initial selection is a stereo 1 kHz sine at −18 dB for 500 ms. One clockwise detent selects 1.1 kHz.
- **Next and Previous** cycle through frequency, level, routing, waveform, pitch and Bench Test. Frequency steps are 1 Hz below 100 Hz, 10 Hz below 1 kHz and 100 Hz above. Level stays between −60 and −18 dB. The pitch wheel selects a sine from the simulator’s 88-note table. Noise and sweeps ignore oscillator frequency.
- **Select then Play** within five seconds starts one burst. Every new burst needs a fresh arm. A field change, detent, second Select, Back, Stop, reset or USB loss cancels the arm. Play or Back during a run requests Stop. Edit between bursts. The PCM loop defers OLED refresh and analog rocker sampling while servicing USB and polling digital Stop controls.
- **Previous from frequency** starts the silent 30-second Bench Test preview. Play pauses, resumes or restarts it after completion. Back exits. Its 14 stages, timer and progress use the [same schedule](../src/bench/sequence.rs) as simulator playback. The preview sends no PCM.
- **Live uploads** require the editor. Home and the silent preview reject new runs and sessions. Status and Stop remain available. Single cases update the editor. The next local arm restores the 500 ms duration. Multi-case runs show LIVE SUITE and leave the local selection intact. During powered sessions, use CLI status for progress and Muted, since the screen can stay on the first queued plan until teardown.

On a fresh boot with other Live clients closed, check Music, Bench entry, wheel edits and return to Home. This sends no arm or Play.

```sh
ECHOLAB_LIVE_MENU=1 cargo test --locked -p echolab-sim --test live_device -- --ignored --nocapture nano_live_round_trip --exact
```

### Powered sessions

For a short offline rehearsal, run `target/release/echolab-sim --bench simulate @examples/bench/session.bench`. The [session example](../examples/bench/session.bench) pairs a 250 ms, 1 kHz stereo sine with a 500 ms, 500 Hz stereo sine at 6 dB lower level. Look for 12,000 and 24,000 frames and two distinct run IDs. Add `--shutdown-timeout` to see the same completed plans followed by fault 51 and cleanup 26. The gap between plans depends on polling and USB timing. For a sample-counted gap, use cases within one plan.

The firmware manages the session across CLI invocations. After each plan the firmware drains with silence, verifies both channels muted, restores the conservative gains and keeps I²S running with zeros. The **Muted** state means the DAC is still powered. Start another session plan within five seconds to reuse it. Use `--bench stop` to shut down now. An abrupt host exit can leave the device waiting for the timeout. Use one controller at a time.

| Command | Behavior |
|---|---|
| `--bench run --scope-only reference` | Original single-plan command. Always proceeds to shutdown. |
| `--bench session --scope-only 'channels;noise'` | Start or continue a session, then leave it muted if time and plan count permit. Check status after expiry to see the shutdown result. |
| `--bench back-to-back --scope-only 'channels;levels'` | Share power across two or more plans and wait for shutdown at the end. |
| `--bench stop` | Request teardown and wait for the result. |

A session accepts up to eight plans, including any already run during that session. Each plan is still bounded to two seconds. The device stops accepting continuations at 27 seconds to leave room for the final plan and teardown in a nominal 30-second window. Stop, loss of USB configuration, a Loader request, idle expiry or the plan limit lead to guarded teardown. Polling Status cannot extend the lease. Playing also covers startup and teardown. The original image latched fault 51 and cleanup 26 at final shutdown. See the [shutdown investigation](cs43131-research.md). A successful plan and a successful shutdown are separate results. Do not reset in a loop to bypass faults.

The current menu supports one-shot Run and sessions. No command falls back to repeated one-shot runs. Live rejects suites over eight plans before upload. If an existing session runs out of capacity, the suite ends at that boundary.

The [wire format](../src/bench/wire.rs) uses one 64-byte Live HID report per command. Opcode 0x0B with magic BENCH uploads and starts a complete plan atomically, queries status or requests Stop. Command 3 opens a session from Idle, Complete or Timed. Command 4 resumes only from Muted with the matching prior run ID in bytes 14–15. Every accepted plan gets a new run ID. A Playing acknowledgement includes queued time. Frames count rendered plan frames, including gaps and excluding the stop fade and zero tail. A stopped run can complete with fewer frames. A failed power-down retains the primary and cleanup codes separately. The earlier combined 179 appears as 51 with cleanup 26. A return to baseline cannot establish PDN_DONE.

### Experimental timed shutdown

Signal Bench retains the 150 ms mute guard, requests headphone power-down and services TX with silence for at least 100 ms after the verified request. Status 1 of `0x11` indicates completion. With `0x10` alone the bench permits the timed path only with clean Status 2, verified mute and power control `0xB6`. The firmware checks ASP power-down and the remaining cleanup. A successful timed path reports state 6, `timed_shutdown` in CLI JSON. The next explicitly armed session can start. An unexpected status or failed check still latches a fault. Legacy amplifier diagnostics and emergency recovery retain the completion requirement.

This scope-only experiment adopts the [Echo Mini delay](https://github.com/berettavexee/echo-mini-newfw/blob/b9791782679c6eed6b7c1a6ddbb3d9e072e6c8aa/ETUDE.md#L3723-L3725). It departs from [Cirrus §4.1.9](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=30), which warns of an unresponsive codec if ASP powers down without completion. Passing register checks cannot establish analog shutdown. The Nano still needs a supervised test covering timed shutdown and the next startup.

## Offline verification and remaining work

- `cargo test --locked --workspace` covers parsing, HID, rendering, local controls, GUI, CLI and buffering. [Matrix tests](../sim/tests/bench_matrix.rs) compare the reference against the original fixed waveform and exercise stereo isolation, levels, sweep curves and noise.
- `./scripts/live-rx-verify.sh --bench` builds the application and feeds host-generated reports through the emulated USB controller. The [Unicorn test](../board/hello/live_bench_verify.py) checks stereo TX words, gaps, malformed and overlapping commands, active Stop, two plans under one startup, powered mute, stale resume rejection, shutdown failure, restart lockout and Loader return. It needs the same Python environment as the other Live emulators and cached simulator dependencies.
- `./scripts/deploy.sh check` verifies the menu offline. `./scripts/deploy.sh install` installs that same profile.

The earlier Live-only candidate used 32,576 of 32,768 RX bytes. Its highest observed stack watermark was 3,560 of 4,096 bytes. Full emulation also checks 96,000 stereo reference frames and idle expiry. To repeat after both checks, run

```sh
target/board-venv/bin/python -B board/hello/live_bench_verify.py --menu64 --full \
  target/deploy/menu64.elf target/live-menu-verify/release/hello \
  target/live-menu-verify/debug/examples/bench_fixture
```

### Phase 4 offline evidence

**2026-12-17, Cortex-M3, live-bench, release z with LTO.** The verified slot SHA-256 is `8efce54282cbf52ce8553b52c9699e648493c23c7197bbe2e810a4ca84a9a319`. The [size spike](firmware-size.md) measures 30,056 RX bytes. A two-case 6,240-frame emulation after the screen checks touched 3,256 bytes of the 4,096-byte stack. That observation is specific to the exercised path.

- The [Thumb verifier](../board/hello/live_bench_verify.py) checked the startup mirror checksum `994e8564`, a simulated GPIO wheel detent and its Live inverse, unarmed Play, arm expiry, Stop, disconnect, reset and preview pause/resume. The 1.1 kHz local run matched all 24,000 stereo frames of the simulator fixture. Early Stop matched the prefix, fade and zero tail.
- Full replay also covered 96,000 reference frames, distinct plans with intervening digital silence, session expiry, timed shutdown, the subsequent startup, fault 51 with cleanup 26, restart rejection and Loader. These checks model transactions and PCM. They cannot measure jack silence.
- The [two-buffer test](../board/tests/bench_stream.rs) checked 1,441,920 stereo frames over forty separate 751 ms plans while exercising input, framebuffer reads and buffer reuse. The handoff model recorded zero underruns and faults with scheduled refills. It has no wall clock. Firmware still uses polled TX.

**Physical evidence remains open.** Verify the actual OLED, wheel and mirrored selection, early Stop and both scope channels. Record terminal state separately from the next startup. Measure FIFO margins, Stop latency, current, temperature, rail timing and isolation before extending output or enabling standalone audio.

### Phase 4 Nano digital evidence

On 2026-12-17 the HW 1.0.0 Nano acknowledged Loader and returned to Live after a primary-only update. Full primary readback matched the 30,056-byte RX candidate above. The secondary SHA-256 remained `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45` before and after. Local readbacks and logs are in `target/deploy/slots-mlltglj1/`.

Startup reported DAC ID `43 13 10` and flags zero. The hardware Live test sent +1 then −1 detent over USB. Each full framebuffer matched the host renderer at 1 kHz, 1.1 kHz and 1 kHz again, with checksums `994e8564`, `7253a8ac` and `994e8564`. Bench status stayed Idle at run 0 with zero frames, faults, cleanup errors and underruns. The OLED health bit was clear. Physical wheel input, visible OLED output and analog playback remain unverified for this build.

### Owner confirmation before the 64 KiB trial

On 2026-12-17 the owner confirmed the controls and output were correct on the 30,056-byte build. The final status before the trial was Timed, run 5, 24,000 frames with zero fault, cleanup and underrun counts. The owner report covers functional behavior. It supplies no stereo measurements, rail measurements or PDN_DONE confirmation. See the [64 KiB migration](firmware-size.md#64-kib-hardware-trial) for subsequent builds.

## First Nano bench status, 2026-12-17

The primary image read back as `5facb21e9a68ab5bf48040724f28f9ee4991a6510d9217c2aeb1b3ded6f13527`. The stock secondary passed verification. Startup returned Idle, run 0. After the owner's Live test, two read-only status checks returned run 1, 86,400 frames (1.8 s), zero reported underruns, fault 51 and cleanup 26. This count matches the channels preset. The status report does not identify the selected plan or establish the analog signal. The device blocked further runs because power-down completion remained unconfirmed.

Use `--bench status` to inspect a latched fault. Switching controllers or relaunching the app does not reset firmware faults.

## Nano Live bench acceptance

**2026-12-17 · Echo Nano HW 1.0.0 · Signal Bench.** The owner confirmed the Live workflow worked as expected with the channel preset and one scope input. This closes the bounded, scope-only milestone.

- **Nano digital.** Primary readback matched `c47b23928bccc06d87af402aa8602efc998ee609f18a93692918ea49b75bbdd9`. The secondary matched stock 1.6.0. The installer reported an unexpected USB identity during reboot. A separate check on the original port verified Live, DAC ID `43 13 10`, startup flags zero and idle run 0 with no faults or underruns before playback.
- **Scope observation.** The owner saw the channel test on one input with the Nano connected over USB and the scope on battery. The trace looked clean at 200 µs/div and noisier at 1 s/div. No noise floor or cause was established. The earlier [reference measurements](rail-bench.md#capture-a-scope-readings) used the fixed-tone image.
- **Remaining evidence.** No post-run register trace establishes which shutdown path ran. Record the terminal state and next startup, then measure both outputs and the supply rails before extending the scope-only limits.

### December 17 Bench64 refresh

**Offline.** The native `live-bench64` image from `45424f1` passed `./scripts/deploy.sh check-bench64` after the Phase 5 merge. The linked lower segment ends at `0x03057704`, leaving 30,972 bytes before the 4 KiB verification page. Thumb replay covered local bursts, early Stop, arm expiry, USB loss, silent preview, shutdown fault handling, two-plan sessions and Loader return. The observed emulated stack watermark was 3,680/4,096 bytes. The [Phase 5 player](phase5.md) still runs in the offline model. This profile opens the Signal Bench editor and keeps its explicit arm and duration limits.

**Nano digital, HW 1.0.0.** Full primary readback matched `4bf64858fba2c0771109ef334554e12811dbdb6a5f9e11a8d952093fafaec0f0`. The stock secondary remained byte-identical. The DAC returned `43 13 10`, startup flags were zero and all three RX64 checks passed. Live wheel +1 and −1 returned `994e8564 → 7253a8ac → 994e8564`. The editor was idle at run 0 with zero frames, faults, cleanup and underruns. No analog burst was armed or measured during installation. See `target/deploy/slots-tajv_7qm/` for the exact image, ELF, readbacks and logs.

## Unified menu

**Offline, December 17, 2026.** The first integrated startup overflowed the emulated 4 KiB stack. Checking the receiver result directly removed the temporary diagnostic frames. The release Thumb replay reported 3,216 bytes used in the instrumented Bench cases. The linked extent is 38,708 bytes, leaving 22,732 before the retained proof page. Emulation checked Home playback rejection, arm expiry, playback, Stop, shutdown faults and Loader return. These are emulator results only.

**Nano digital, HW 1.0.0.** Loader readback of the full primary matched SHA-256 `3044a8c7ceb3297db0500f811dfee6c73f11723588a7a93e5f31db7f384a2cec`. Both secondary reads matched stock 1.6.0 byte for byte. The previous primary matched the saved December 17 bench64 refresh. Local evidence is in `target/deploy/slots-d2jzacr2`. Live returned with DAC ID 43 13 10 and passed high-address and scratch proofs. Home `a67b2f13` → Music → SD OFFLINE → Back → Signal Bench → 1 kHz → 1.1 kHz → 1 kHz → Back restored Home. Live reported idle, run ID 0, zero frames, faults, cleanup errors and underruns.

**Analog and physical controls.** No output was armed or measured on this installation. Inputs came through Live. Physical OLED tests await replacement hardware.
