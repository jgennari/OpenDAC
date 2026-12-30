# Desktop playback qualification

Run from the repository root with the Rust workspace dependencies already in
Cargo's cache and Node.js 24 or later. Point `NANO_RX` at an existing linked
player ELF or raw RX image. The qualifier reads the image and runs a single
ignored desktop test in release mode.

```sh
NANO_RX=/absolute/path/to/player.bin node scripts/qualify-playback.mjs \
  --device desktop --suite playback --seconds 30 --label "desktop replay"
node --test scripts/qualify-playback.test.mjs
```

For PowerShell, set the image path before invoking Node. Paths with spaces
can be passed as quoted values.

```powershell
$env:NANO_RX = 'C:\OpenDAC builds\player.bin'
node scripts/qualify-playback.mjs --device desktop --suite playback --out 'target/qualification/my run'
```

The default fixture plays for 30 seconds. Choose an integer from 5 to 120
seconds. The test also needs time for boot, navigation, EOF and post-EOF
controls. Add `--out DIR` to choose a new report directory. Otherwise the CLI
creates a fresh run directory under `target/qualification/`. Keep the directory
private. The reports record the source commit and dirty state, image path,
size and SHA-256, host details and optional operator label. `report.json` is
machine-readable, `report.md` summarizes the checks, and `playback.log` holds
the Cargo and test output when the test launches. On POSIX the directory is
owner-only and report files are written with mode 0600. On Windows, use a
location with private inherited permissions.

To run the Rust test directly and print the measurements without writing a report:

```sh
NANO_RX=/absolute/path/to/player.bin OPENDAC_PLAYBACK_SECONDS=30 \
  cargo test --offline --locked --release -p opendac-sim --bin opendac-sim \
  tests::native_running_audio_realtime -- --ignored --exact --nocapture
```

| Measurement | Passing limit |
| --- | --- |
| Play to first nonzero PCM | Under 500 ms by host observation and under 24,000 callback frames |
| Callback underruns | Zero during initial playback and the control sequence |
| Pre-render queue | At least 480 frames in steady playback after trimming 250 ms at each end. Initial peak 7,200–11,280 frames and overall peak no higher than 11,280 |
| EOF and drift | Audible length within 480 frames of the generated tone. Wall time between the first and last audible callbacks within 100 ms of the scheduled interval |
| Stereo signal | Left 997 Hz and right 1,499 Hz, each within 2 Hz by positive zero crossings |
| Restart and resume | Restart and Select resume within 550 ms. Play resume within 400 ms |
| Pause and mute | Select pause within 350 ms, Play pause within 300 ms, focus mute within 100 ms with no queued PCM leak |
| OLED controls | Rotation and wheel hold change the observed frame within 1,200 ms while playback continues |

The test uses the native simulator worker and native PCM buffer. A test thread
calls the buffer renderer on a 10 ms, 48 kHz schedule. The first playback runs
without GUI ticks. Control timings run from dispatch to the callback block with
first audio, the first block of sustained silence in the observation window, or
the tick that observes the OLED change. The simulated clock follows the host
scheduler, so callback timing is sensitive to host load. Underruns count
starvation after prefill, excluding intentional draining at EOF.

The CLI returns a nonzero status for a failed test, a changed input image,
missing or malformed measurements, or measurements outside their limits. CI runs
the CLI and its Node tests on Linux, macOS and Windows using the verified release
player image. The CLI prints parsed numerical observations and their status
for CI while keeping image and report paths in the private files. This qualifies the simulator callback path. OS audio API latency,
audio device clock drift and physical Nano digital or analog output require
separate measurements.

## Local replay with the retained player image

On macOS arm64, the five-second run reported a 733 ms onset, seven callback
underruns and a zero-frame steady queue minimum. Qualification failed and
the control measurements were unavailable. A separate default-duration run
failed during initial OLED navigation. The unchanged test also failed its
existing onset check against the same image. These runs establish the
failure path. See [subsequent passing runs and limitations](../verification/v070-matrix.md).
