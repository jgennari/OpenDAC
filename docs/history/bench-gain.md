# Live bench gain sweep

Use the private `bench-gain` firmware with the scope connected and headphones and speakers disconnected. This image retains digital-only boot, bench route selection, unity PCM and the compensated volume curve used for the captures. The bench curve adds 25 half-dB counts to the quarter-scale curve, compensating for the 12.04 dB rise from unity PCM with about 0.46 dB lower nominal gain. Its 100% baseline is code 61 (−30.5 dB). The standard v0.2.6 hardware image boots on route 2 and reaches code 0 through its wheel. [Private build recipe](pinned-deploy.md#offline-verification-and-private-gain-sweep-image)

The NTG2 protocol runs over Live HID. The request opcode is `0x19`. A client requires a `0x99` response with the `NTG2` signature before attempting an override. Earlier NTG1 firmware fails this check. **The Python HID helper was retired in v0.3.0** with the other Python bench tooling; the protocol evidence and recorded sweep below remain. The private firmware still implements NTG2.

On the Nano, select codec IRQ output (mode 2), start the existing `ECHO01.WAV` scope fixture from the beginning, and leave Now Playing visible. Manually set the effective volume to 100%. The log records absolute codec attenuation in half-dB counts, independent of the UI percentage. Overrides run from baseline code 61 (−30.5 dB) through code 0 (0 dB). Telemetry can report codes up to 145 (−72.5 dB) during normal playback or ramping. Code 255 means muted or unavailable.

**Historical commands, removed in v0.3.0.** The retired Python client read the current state, tried a single step and restore, or swept from the verified −30.5 dB baseline to −12.5 dB in 2 dB steps. Start `ECHO01.WAV` again before the series so the entire sweep fits in the fixture.

```sh
mkdir -p target/bench026
python3 scripts/bench_gain.py read
python3 scripts/bench_gain.py --log target/bench026/step.jsonl set -28.5
python3 scripts/bench_gain.py --log target/bench026/step.jsonl set -30.5
python3 scripts/bench_gain.py --log target/bench026/series.jsonl series --hold 2 \
    -30.5 -28.5 -26.5 -24.5 -22.5 -20.5 -18.5 -16.5 -14.5 -12.5
```

The first comparison measurement at −12.5 dB (code 25) should read about 59 mV RMS. The `ECHO01` sine peaks at 8192 counts in signed 16-bit PCM, so its amplitude is ¼ of full scale. At nominal 1 V RMS for a full-scale sine, the expected level is `1 V × 0.25 × 10^(−12.5/20)` ≈ 59 mV RMS.

The single-step command leaves its verified level applied. The series waits for verified application before timing each hold, then returns to −30.5 dB and checks the readback. The historical client printed UTC timestamps and wrote the same records to the supplied JSONL file. Each record includes the event and, where available, the source frame count or reported gain state. `--log` preceded the subcommand. Louder requests may advance by at most 2 dB per step. Returning to −30.5 dB can be done in one step.

Writes require the active, unpaused Now Playing screen for the selected WAV and its expected title and duration. Playback must advance at 48 kHz with the exact fixture frame count, healthy status, mode 2, effective UI volume 100%, and a settled gain. The default fixture is `ECHO01` (`1:00`, 2,880,000 frames). Start early enough for the requested holds and restore. Keep the controls steady during the sweep. The historical client used read-only status checks between requests and sent no wheel or playback input.

An error aborts the sequence. If a write may have taken effect, the client queried the current state and attempted to verify −30.5 dB when the same playback still passed its guards. An ambiguous gain write is never repeated. If it reported `restore_failed`, stop playback on the Nano before continuing. Check the scope capture independently before moving to a louder level.

The retired client had simulated Live transport tests. The unloaded captures provide separate physical output evidence. Distortion and transients remain follow-up measurements. [Unloaded results](../verification/measure-tone.md#unloaded-full-scale-pcm-results)

## Full-scale unloaded test

The unloaded sweep is complete. The 0 dB hold reached approximately 992/986 mV AC RMS with no visible clipping. [Capture records](../verification/measure-tone.md#unloaded-full-scale-pcm-results)

**Historical full-scale fixture, removed in v0.3.0.** The retired `scripts/scope_wavs.py --full-scale` generator made `target/bench026/full/FULL01.WAV` from the repository root. Current `cargo run --offline --locked --quiet -p echolab-xtask -- scope-wavs` writes only the quarter-scale 48 kHz `ECHO01.WAV` and `ECHO02.WAV` fixtures to `~/Downloads/EchoLab-Scope` and has no `--full-scale` option.

```sh
python3 scripts/scope_wavs.py --full-scale
```

The fixture is 75 seconds of 48 kHz stereo PCM16 (3,600,000 frames), with 1 kHz on the left and 500 Hz on the right. Both channels peak at 32767 counts and have 100 ms linear fades at both ends. For the unloaded test, connect the scope to the outputs and disconnect headphones, speakers, and dummy loads. Set the scope range for the guarded peak measurement. At 0 dB codec attenuation, a nominal 1 V RMS full-scale sine corresponds to about 1.41 V peak and 2.83 V peak-to-peak per channel. Measure the actual peak and check the waveform for clipping on both channels.

Start `FULL01.WAV` from the beginning in codec IRQ mode at 100% UI volume, with Now Playing showing `FULL01`, `WAV`, and `1:15`. **Historical command, removed in v0.3.0.** The retired client took `--fixture FULL01` before the subcommand. The series started from the verified −30.5 dB baseline, advanced by at most 2 dB per step, held the guarded peak at 0 dB, and verified the return to baseline. Start immediately after playback begins to leave time for the holds and restore.

```sh
python3 scripts/bench_gain.py --fixture FULL01 --log target/bench026/full/series.jsonl series --hold 2 \
    -28.5 -26.5 -24.5 -22.5 -20.5 -18.5 -16.5 -14.5 \
    -12.5 -10.5 -8.5 -6.5 -4.5 -2.5 -0.5 0
```
