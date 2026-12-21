# Audio tools on the Nano

> **Historical bench tooling.** References below to `scripts/deploy.sh` and the retired Python/Unicorn verifiers are historical; those scripts were removed in v0.3.0. Current host checks use the Rust `cargo` suites.

### Local controls and Live

Home starts on Music. Turn the wheel to choose Sine Tone, Note to Hz, Waveform, Noise, Sweep, Stereo Check or Bench Test. Select opens the tool. Press Play on the item or inside the tool to start. Press Play or Back during playback to stop. Edits take effect on the next run. Music reports SD OFFLINE until the card driver is connected. Screen Timeout has no audio action.

The [shared generator](../../src/signal.rs) produces stereo PCM at 48 kHz. Tones, notes, waveforms, noise and stereo checks last two seconds. Sweeps last ten seconds. Bench Test uses the [14-stage, 30-second sequence](../../src/signal/sequence.rs). The Nano shows the Stop action while streaming and defers panel refresh until teardown. The emulator displays the same firmware frames.

The dedicated editor, upload commands, suite files, arming step and USB requirement for local Play have been removed. Play can energize the output directly. Use only a supervised, unloaded scope until electrical qualification. Keep headphones and speakers disconnected. No automatic playback runs at boot.

<a id="experimental-timed-shutdown"></a>

### Timed shutdown

The audio path retains the 150 ms mute guard, requests headphone power-down and services TX with silence for at least 100 ms after the verified request. Status 1 of `0x11` indicates completion. With `0x10` alone the bench permits the timed path only with clean Status 2, verified mute and power control `0xB6`. The firmware checks ASP power-down and the remaining cleanup. The codec driver distinguishes timed shutdown internally. The menu clears the Live audio flag on failure and blocks another start. An unexpected status or failed check still latches a fault. Legacy amplifier diagnostics and emergency recovery retain the completion requirement.

The [v0.2 player policy](../history/shutdown-v02.md#v02-decision) adopts the [Echo Mini delay](https://github.com/berettavexee/echo-mini-newfw/blob/b9791782679c6eed6b7c1a6ddbb3d9e072e6c8aa/ETUDE.md#L3723-L3725). It departs from [Cirrus §4.1.9](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=30), which warns of an unresponsive codec if ASP powers down without completion. Passing register checks cannot establish analog shutdown. The Nano still needs a supervised test covering timed shutdown and the next startup.

## Offline verification and remaining work

Run `./scripts/deploy.sh check` on the bench Mac. Thumb replay (historical script, removed in v0.3.0) starts each generator, checks for nonzero output, requests early Stop, verifies remute and injects a shutdown timeout to test restart lockout. Menu replay (historical script, removed in v0.3.0) checks Settings, Music, Loader and damaged-proof handling. Host tests compare every Bench Test frame with the individual generators. Run the navigation-only hardware test with other Live clients closed on a fresh boot.

```sh
ECHOLAB_LIVE_MENU=1 cargo test --locked -p echolab-sim --test live_device -- --ignored --nocapture nano_live_round_trip --exact
```

## Direct playback

**Offline, December 17, 2026.** All seven tool categories produced PCM and stopped in Thumb replay. Bench Test began on the left channel. The instrumented runs used at most 1,996 of 4,096 stack bytes in emulation. The 64 KiB build occupies 34,100 bytes before padding and leaves 27,340 bytes free before the high verification page. The 30-second schedule is verified on the host. The Thumb tests interrupt playback early.

**Nano digital, HW 1.0.0.** The installed primary matched SHA-256 `21a8451de2658cede8c0e969a46100710ec66e8c75af99bbd4fd45acbf32fad0`. Both secondary readbacks matched stock. Loader returned to Live with DAC ID 43 13 10, audio capability set, OLED unavailable and all three high-page and scratch checks passing. Ten Live inputs exercised Music, SD OFFLINE, tone editing, Screen Timeout and return to Music. Every mirror matched the host, with Home checksum `d3954e11` before and after. The local capture directory is `target/deploy/slots-1fngydws`.

**Electrical qualification remains open.** The hardware navigation test sends no Play. Full-duration playback, analog levels, both channels, supply rails, shutdown and restart still require measurement.

## Historical measurements

These results refer to earlier builds. Their commands, screens and limits have been retired.

### Phase 4 offline evidence

**2026-12-17, Cortex-M3, live-bench, release z with LTO.** The verified slot SHA-256 is `8efce54282cbf52ce8553b52c9699e648493c23c7197bbe2e810a4ca84a9a319`. The [size spike](../firmware/firmware-size.md) measures 30,056 RX bytes. A two-case 6,240-frame emulation after the screen checks touched 3,256 bytes of the 4,096-byte stack. That observation is specific to the exercised path.

- The former Thumb verifier checked the startup mirror checksum `994e8564`, a simulated GPIO wheel detent and its Live inverse, unarmed Play, arm expiry, Stop, disconnect, reset and preview pause/resume. The 1.1 kHz local run matched all 24,000 stereo frames of the simulator fixture. Early Stop matched the prefix, fade and zero tail.
- Full replay also covered 96,000 reference frames, distinct plans with intervening digital silence, session expiry, timed shutdown, the subsequent startup, fault 51 with cleanup 26, restart rejection and Loader. These checks model transactions and PCM. They cannot measure jack silence.
- The two-buffer test (historical source: `../../board/tests/diagnostic_stream.rs`) checked 1,441,920 stereo frames over forty separate 751 ms plans while exercising input, framebuffer reads and buffer reuse. The handoff model recorded zero underruns and faults with scheduled refills. It has no wall clock. Firmware still uses polled TX.

**Physical evidence remains open.** Verify the actual OLED, wheel and mirrored selection, early Stop and both scope channels. Record terminal state separately from the next startup. Measure FIFO margins, Stop latency, current, temperature, rail timing and isolation before extending output or enabling standalone audio.

### Phase 4 Nano digital evidence

On 2026-12-17 the HW 1.0.0 Nano acknowledged Loader and returned to Live after a primary-only update. Full primary readback matched the 30,056-byte RX candidate above. The secondary SHA-256 remained `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45` before and after. Local readbacks and logs are in `target/deploy/slots-mlltglj1/`.

Startup reported DAC ID `43 13 10` and flags zero. The hardware Live test sent +1 then −1 detent over USB. Each full framebuffer matched the host renderer at 1 kHz, 1.1 kHz and 1 kHz again, with checksums `994e8564`, `7253a8ac` and `994e8564`. Bench status stayed Idle at run 0 with zero frames, faults, cleanup errors and underruns. The OLED health bit was clear. Physical wheel input, visible OLED output and analog playback remain unverified for this build.

### Owner confirmation before the 64 KiB trial

On 2026-12-17 the owner confirmed the controls and output were correct on the 30,056-byte build. The final status before the trial was Timed, run 5, 24,000 frames with zero fault, cleanup and underrun counts. The owner report covers functional behavior. It supplies no stereo measurements, rail measurements or PDN_DONE confirmation. See the [64 KiB migration](../firmware/firmware-size.md#64-kib-hardware-trial) for subsequent builds.

## First Nano bench status, 2026-12-17

The primary image read back as `5facb21e9a68ab5bf48040724f28f9ee4991a6510d9217c2aeb1b3ded6f13527`. The stock secondary passed verification. Startup returned Idle, run 0. After the owner's Live test, two read-only status checks returned run 1, 86,400 frames (1.8 s), zero reported underruns, fault 51 and cleanup 26. This count matches the channels preset. The status report does not identify the selected plan or establish the analog signal. The device blocked further runs because power-down completion remained unconfirmed.

Switching controllers or relaunching the app does not reset firmware faults.

## Nano Live bench acceptance

**2026-12-17 · Echo Nano HW 1.0.0 · the former editor.** The owner confirmed the Live workflow worked as expected with the channel preset and one scope input. This closes the bounded, scope-only milestone.

- **Nano digital.** Primary readback matched `c47b23928bccc06d87af402aa8602efc998ee609f18a93692918ea49b75bbdd9`. The secondary matched stock 1.6.0. The installer reported an unexpected USB identity during reboot. A separate check on the original port verified Live, DAC ID `43 13 10`, startup flags zero and idle run 0 with no faults or underruns before playback.
- **Scope observation.** The owner saw the channel test on one input with the Nano connected over USB and the scope on battery. The trace looked clean at 200 µs/div and noisier at 1 s/div. No noise floor or cause was established. The earlier [reference measurements](../history/rail-bench.md#capture-a-scope-readings) used the fixed-tone image.
- **Remaining evidence.** No post-run register trace establishes which shutdown path ran. Record the terminal state and next startup, then measure both outputs and the supply rails before extending the scope-only limits.

### December 17 Bench64 refresh

**Offline.** The native `live-bench64` image from `45424f1` passed `./scripts/deploy.sh check-bench64` after the Phase 5 merge. The linked lower segment ends at `0x03057704`, leaving 30,972 bytes before the 4 KiB verification page. Thumb replay covered local bursts, early Stop, arm expiry, USB loss, silent preview, shutdown fault handling, two-plan sessions and Loader return. The observed emulated stack watermark was 3,680/4,096 bytes. The [Phase 5 player](../history/phase5.md) still runs in the offline model. This profile opens the the former editor editor and keeps its explicit arm and duration limits.

**Nano digital, HW 1.0.0.** Full primary readback matched `4bf64858fba2c0771109ef334554e12811dbdb6a5f9e11a8d952093fafaec0f0`. The stock secondary remained byte-identical. The DAC returned `43 13 10`, startup flags were zero and all three RX64 checks passed. Live wheel +1 and −1 returned `994e8564 → 7253a8ac → 994e8564`. The editor was idle at run 0 with zero frames, faults, cleanup and underruns. No analog burst was armed or measured during installation. See `target/deploy/slots-tajv_7qm/` for the exact image, ELF, readbacks and logs.

## Unified menu

**Offline, December 17, 2026.** The first integrated startup overflowed the emulated 4 KiB stack. Checking the receiver result directly removed the temporary diagnostic frames. The release Thumb replay reported 3,216 bytes used in the instrumented Bench cases. The linked extent is 38,708 bytes, leaving 22,732 before the retained proof page. Emulation checked Home playback rejection, arm expiry, playback, Stop, shutdown faults and Loader return. These are emulator results only.

**Nano digital, HW 1.0.0.** Loader readback of the full primary matched SHA-256 `3044a8c7ceb3297db0500f811dfee6c73f11723588a7a93e5f31db7f384a2cec`. Both secondary reads matched stock 1.6.0 byte for byte. The previous primary matched the saved December 17 bench64 refresh. Local evidence is in `target/deploy/slots-d2jzacr2`. Live returned with DAC ID 43 13 10 and passed high-address and scratch proofs. Home `a67b2f13` → Music → SD OFFLINE → Back → the former editor → 1 kHz → 1.1 kHz → 1 kHz → Back restored Home. Live reported idle, run ID 0, zero frames, faults, cleanup errors and underruns.

**Analog and physical controls.** No output was armed or measured on this installation. Inputs came through Live. Physical OLED tests await replacement hardware.
