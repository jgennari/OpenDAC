# Chromium playback qualification

Run `./scripts/build-dist.sh --verify` before tagging. The verification manifest must show both `web-firmware` and `web-firmware-repeat` passing. Branch CI also launches Chromium twice on the same staged site. A failed first run stops verification. A failed second run invalidates the pair. Investigate the failing log and start a fresh pair after addressing the issue.

For a focused check against an existing bundle, run `./scripts/nano-smoke.sh target/dist/web --release v0.5.5` after installing the [browser prerequisites](../../sim/web/README.md). Use the staged version. Keep other CPU-intensive tests separate. Compare the same machine, Chrome version, power conditions and 30-second fixtures across builds.

## Reading the log

The [test harness](../../scripts/nano-smoke-audio.mjs) measures the existing worker in Chromium during natural playback. It times each WebAssembly tick from the first through the last PCM-producing tick, including intervening ticks without audio. It divides stereo PCM duration by this active wall time to estimate `realtimeFactor`. Values below 1 mean the worker cannot keep up. Values above 1 leave some time for scheduling, message passing and other work. The estimate excludes waits between ticks and includes any preemption during a tick. The test leaves the normal audio queue and firmware in place.

- `maxDeliveryMs` measures the longest interval between PCM messages sent by the worker, including deliberate waits for playback credit.
- `minReserveMs` measures the time remaining before the previous Web Audio buffer ends when a new one is scheduled. A negative value means a late submission. `minimumAtSeconds` locates this submission relative to the start of the audible signal.
- `firstGapSeconds` locates the first break in scheduled audio or stays null for continuous playback. The AudioWorklet independently measures output silence and missing capture frames.

Both 48 kHz WAV and 96 kHz FLAC require zero output underruns and zero queue gaps on every run. The timing probe is diagnostic. The pitch, duration, continuity and control latency assertions still run.

## Reproducing the failure

A [branch run with the v0.5.4 playback code](https://github.com/jgennari/OpenDAC/actions/runs/51251863326) recorded 46 FLAC queue gaps and 46 destination underruns with no missing capture frames. On an M1 Max with Chromium 159 the published player and emulator produced FLAC at about 1.21× with 139 ms minimum reserve in an initial local profile. Under concurrent workspace builds, production fell to 0.36× and the first gap appeared 264 ms into playback. That run timed out after 32 gaps. CPU contention can reproduce the symptom. The prior CI logs cannot establish which processes consumed time on the runners.

With the v0.5.5 interpreter and the same published v0.5.4 player, a local FLAC pass reached 1.71× with 45 ms minimum reserve and zero gaps. The WAV phase in that run missed its deadline under load, so the run failed overall. Compare both metrics and qualify the complete bundle separately.

See the [Thumb loop checks](055-thumb.md) for the interpreter changes and equivalence tests.
