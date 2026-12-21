# Verify and measure a stereo scope capture

`echolab-xtask measure-tone` analyzes a saved capture for [Objective 3](../ROADMAP.md#3-prove-controlled-analog-output--complete-for-live-bench-use). The verification below uses synthetic waveforms. Objective 4 carries forward electrical qualification and measurement of both channels. [Analog evidence](analog-evidence.md)

## Generate the v0.2.6 stimuli

**Historical command, removed in v0.3.0.** The `scripts/bench_tone.py` stimulus generator was retired with the Python tooling. The fixture definitions and recorded results below remain.

```sh
python3 -B scripts/bench_tone.py target/bench026
```

| File | Left | Right | Use |
| --- | --- | --- | --- |
| `calibration-stereo.wav` | 1 kHz, 4096 counts peak (−18.06 dBFS) | 2 kHz, 2048 counts peak (−24.08 dBFS) | Identify the channels and check time scaling |
| `measurement-stereo.wav` | 1 kHz, 4096 counts peak (−18.06 dBFS) | Identical to left | Compare balance and output level across firmware and gain settings |

Both files are 48 kHz signed 16-bit stereo RIFF PCM, with 480,000 frames (10 seconds) and a 10 ms linear fade at each end. The levels are digital sine peaks relative to 32768 counts. Get the actual voltage reference from the scope. Use the steady portion away from the file fades for level measurements. For a manual Stop capture, stop during the steady portion and mark the event independently of the observed voltage decay.

## Verify FNIRSI DPOS350P captures offline

The bench scope previously exposed USB storage. Start the comparison unloaded, with headphones and speakers disconnected. Use the private NTG2 image for gain-sweep reproduction. Record whether the firmware uses quarter-scale or unity PCM alongside each codec code so the two gains can be compared together.

1. Connect and record the physical channel mapping, for example CH1 to left and CH2 to right. Play the calibration file. Freeze an acquisition containing both steady traces and save the scope’s `Waveform/*.wav` and a matching screenshot from that same acquisition. Record scope firmware, acquisition mode, sample rate or record length if displayed, time/div and trigger position. For each channel record coupling, V/div, probe factor, inversion, vertical zero marker and visible cursor or measurement values. Record the player firmware, wheel position, codec setting where known, stimulus and load. Preserve the original waveform and screenshot together.
2. Inspect local copies with the command below. **Historical command, removed in v0.3.0.** The retired `scripts/fnirsi_capture.py` inspector recorded the size, SHA-256 and raw head and tail bytes of each file, with repeatable `--offset` arguments to inspect other waveform regions. A `.wav` suffix alone does not establish RIFF PCM or imply units for the stored samples.
3. Compare captures that differ in one setting at a time. Useful pairs include a changed timebase, a changed V/div or vertical position on one channel, and swapped scope input leads. Keep the stimulus and playback level fixed. Document any inferred layout with byte offsets, sample encoding and stride, channel count and layout, sample count and the exact settings under which it was checked. Reconcile those values with the file length and explain any padding or extra records. Use the screenshot from each acquisition as its own reference.
4. Check the decoded candidate in the same frozen view before writing CSV. The 1 ms left and 0.5 ms right periods should agree with the scope’s cursor intervals and establish channel order with the recorded wiring. Check sample interval independently against the displayed sampling or record span, and account for any crop between the file and screen and the trigger’s time origin. For each channel compare peak-to-peak swing and voltage relative to its zero marker in DC coupling. Check a visible rising edge for polarity and trigger alignment. Verify that volts per count and zero offset agree after changing V/div or vertical position. Record tolerances based on the scope and screenshot resolution, the expected and observed values, and any mismatch. The digital amplitude ratio alone cannot calibrate volts per count.
5. Repeat those checks on another saved pair before accepting the mapping. Establish that both channels share the same sample times, especially if acquisition settings or channel count affect sample depth. If the byte layout, timebase, voltage scale, polarity, origin or channel mapping is unresolved, retain the raw pair and stop before conversion. Only export simultaneous samples to CSV once those checks pass for the format and acquisition mode in use. Preserve the evidence and record the decoder revision or conversion command alongside each CSV.

```sh
python3 -B scripts/fnirsi_capture.py \
  target/bench026/capture/known.wav target/bench026/capture/known.bmp \
  > target/bench026/capture/inspection.json
```

Use the filenames from the saved pair in place of `known.wav` and `known.bmp`. The retired inspector read files and emitted JSON. The screenshot comparison is manual. Saved short-timebase waveform and screenshot pairs support a display layout of two consecutive blocks of 23,752 big-endian unsigned 16-bit values, CH1 then CH2. The big-endian word at byte 16 points to the first block. The evidence does not establish raw ADC sample times or absolute volts.

## Reduce a stepped gain sweep

Use one continuous acquisition of a steady stereo tone with known channel frequencies. At 200 ms/div, ten divisions cover 2 seconds. The stored span corresponds to about 11,876 display values per second per channel, or about 12 per 1 kHz cycle and 24 per 500 Hz cycle. Keep probe factors, coupling, V/div, vertical positions, load and playback volume fixed. Start with DC coupling and fixed vertical scales that leave room for the loudest planned step. With the opt-in NTG2 firmware, code 61 (−30.5 dB) is the baseline. Codes 59 and 55 give +1 and +3 dB relative to it. Keep each louder step within 2 dB. Aim for at least 350 ms of steady tone per level and keep the file fades outside the sweep. Save the matching frozen screenshot and log the verified applied codes and their timing. Check that the visible levels agree with the log, that the traces stay on scale, and that the capture has no persistence overlay, sweep wrap or dropped segments. [Bench gain procedure](bench-gain.md)

**Historical command, removed in v0.3.0.** The retired `scripts/fnirsi_sweep.py` reducer was run as below. The sweep procedure and results remain evidence.

```sh
python3 -B scripts/fnirsi_sweep.py target/bench026/sweep/known.wav \
  --span-s 2 --frequencies-hz 500 1000
```

Supply frequencies in scope channel order. The saved `ECHO01` sweep pairs below have 500 Hz on CH1 and 1 kHz on CH2. The physical left/right assignment remains unresolved. A 2 kHz tone falls below the tool's minimum of eight stored values per cycle at this span.

The retired reducer divided the stored display words into equal bins (40 by default) and fit an AC tone with an independent DC term in each channel. It reported the first stable stereo plateau as 0 dB per channel. Three consecutive usable bins with no more than 0.35 dB spread per channel formed a plateau by default. The reported within-plateau spread measures repeatability across bins. Weak or poorly fitted tones and changes within a bin are flagged and excluded. A single plateau or absent baseline is insufficient to quantify a sweep. Match the inferred boundaries and first plateau to the screenshot and applied-code log.

Short-timebase checks at 500 µs/div estimated −6.17/−6.05 dB at 50% against 100%. At the same playback setting, changing from 10 to 20 mV/div gave −0.07/+0.08 dB after scale correction. The separate −17 dB capture was +1.13/+0.92 dB against the earlier −18 dB capture, with reversed frequencies and unverified wheel and track identity. These are relative CH1/CH2 fundamental amplitudes. The JSON positions are approximate display coordinates. Repeat at a faster timebase if a tone is incoherent or the relative gain depends on span. Calibrated voltage, DC, ADC timing and distortion require independently verified measurements.

## Unloaded quarter-scale results

These local pairs are under `target/bench026/sweep/`. All used quarter-scale `ECHO01` playback at 100% in codec IRQ mode. Gain labels describe the codec setting. The stepped captures used 200 ms/div and the sustained hold used 500 µs/div, with 50 mV/div, 1× probes, DC coupling and 20 MHz bandwidth.

| Saved pair | Observed result |
| --- | --- |
| `capture7-0l4Wd1/16.wav` + `22.bmp` | The −7, −11, −9 and −7 dB plateaus gave approximately 0, −4, −2 and 0 dB on both channels. |
| `capture1-eHWYC6/17.wav` + `23.bmp` | Corrected mapping places the three plateaus at −9, −7 and −5 dB. The relative CH1/CH2 rises were +1.98/+1.99 and +3.96/+3.99 dB. The trailing screen is blank after about 1.84 s. |
| `capture0-LVde52/18.wav` + `24.bmp` | Four plateaus are consistent with −7, −5, −3 and −1 dB, with about 2 dB per step. The visible trace ends near 1.65 s before the 0 dB step. The log confirms the 0 dB register readbacks separately. |
| `max-8GtHi5/19.wav` + `25.bmp` | The sustained 0 dB hold gave approximately 62.55/62.32 mV AC RMS from 500 Hz/1 kHz display fits. The traces show no visible flattening. CH1’s 600.9 Hz measurement-strip reading conflicts with 2.5 visible cycles in 5 ms. |

The scope and gain log have separate time references. The RMS estimates use the display scale. The later full-scale capture used unity PCM. Dummy loads, distortion, and startup and Stop transients remain follow-up measurements. [Full-scale results](#unloaded-full-scale-pcm-results)

## Unloaded unity PCM results

The FNIRSI DPOS350P captures under `target/bench026/unity/` used unity renderer gain at 100% UI in codec IRQ mode 2. The 48 kHz `ECHO01` source peaks at 8192/32768 (−12.04 dBFS). The gain settings below refer to the codec, including the 0 dB hold. Values are provisional display-derived AC RMS estimates in CH1/CH2 order (500 Hz/1 kHz). The physical left/right assignment remains unresolved.

| Local capture | Codec gain and estimated CH1/CH2 output |
| --- | --- |
| `capture12-dz7F6u` | −12.5 dB gave 59.46/59.10 mV. Relative to the quarter-scale 0 dB hold, the change was −0.44/−0.46 dB, consistent with the expected −0.46 dB. |
| `capture65-SvbuFz` | −10.5, −8.5 and −6.5 dB gave 74.33/74.12, 93.71/93.20 and 117.98/117.40 mV in the last three stable plateaus of `22.wav`. Step sizes were 1.99–2.01 dB across both channels. |
| `capture05-XDgxfZ` | −4.5, −2.5 and −0.5 dB gave 147.96/147.43, 186.01/185.21 and 234.32/232.83 mV. Step sizes were 1.98–2.01 dB across both channels. |
| `max-5mptyh` | A 29.4 s hold at 0 dB gave about 247.6/246.0 mV from both WAV fits, about 0.48 dB above the −0.5 dB plateau. The frozen display showed 247/245 mV RMS and 746/742 mVpp with no obvious flattening. |

The sweeps used 20 MHz bandwidth and the 0 dB hold used 150 MHz. Both saved WAVs at 0 dB fit 500 Hz/1 kHz, and the frozen screenshot has no unique WAV pairing.

## Unloaded full-scale PCM results

**Historical fixture generator, removed in v0.3.0.** The retired `python3 -B scripts/scope_wavs.py --full-scale` generated `target/bench026/full/FULL01.WAV` when the file was absent. The fixture is 75 seconds of 48 kHz stereo PCM16 with 1 kHz left and 500 Hz right, a peak of 32,767 counts, and 100 ms linear fades at both ends. Current `cargo run --offline --locked --quiet -p echolab-xtask -- scope-wavs` writes only the quarter-scale 48 kHz `ECHO01.WAV` and `ECHO02.WAV` fixtures to `~/Downloads/EchoLab-Scope` and has no `--full-scale` option.

The unloaded FNIRSI DPOS350P captures used the private NTG2 image with unity PCM at 100% UI in codec IRQ mode 2. Each directory below is under `target/bench026/full/` and contains `notes.md` and `comparison.txt`. Values are approximate display-derived AC RMS in CH1/CH2 order (500 Hz/1 kHz). The physical jack left/right assignment remains unresolved.

| Local capture | Codec gain and estimated CH1/CH2 output |
| --- | --- |
| `capture12-7huVmn` (`26.wav`, `31.bmp`) | The 46.8 s hold at −12.5 dB gave 235.0/233.5 mV, about 0.45 dB below the unloaded `ECHO01` 0 dB hold (expected 0.46 dB below). The notes record zero underruns. |
| `capture65-nCjpVA` (`27.wav`, `32.bmp`) | −10.5, −8.5 and −6.5 dB gave 295.7/293.7, 372.1/369.8 and 468.4/465.9 mV. |
| `capture05-WxNdCn` (`28.wav`, `33.bmp`) | −4.5, −2.5 and −0.5 dB gave 590.9/589.1, 743.6/740.9 and 936.2/931.8 mV. The repeated −4.5 dB plateau gave 590.3/587.0 mV. |
| `capture00-FqhFI1` (`29.wav`, `34.bmp`) | The 39.2 s hold at 0 dB gave 991.9/985.9 mV, +12.51 dB on each channel relative to the −12.5 dB hold. The scope showed 2.86/2.85 Vpp and rounded peaks without visible clipping. |

The sweeps tracked approximately 2 dB steps. The fits exclude partial plateaus, transition bins and the blank tail where present. Both sweeps and both holds ended with restoration to code 61 (−30.5 dB) and a muted Stop. The captures used 1× probes and DC coupling, with 200 ms/div for the sweeps and 500 µs/div at 150 MHz bandwidth for the holds.

The scope fits support relative gain and a visual clipping check with the jack unloaded. Calibrated voltage and sample timing, distortion, stock comparison, representative dummy loads, and startup and Stop transients remain open. The 0 dB endpoint is a bench observation from the private image. The standard v0.2.6 image uses code 0 at 100% wheel volume. Its physical install and playback after USB reset and battery cold boot need separate evidence. [Standard firmware behavior](native-player-build.md#playback-and-qualification-modes)

## Prepare the capture

Export a verified waveform to a CSV with the header `time_s,left_v,right_v`. Each row holds one timestamp in seconds and simultaneous left and right samples in volts. Timestamps must be finite and strictly increasing. Negative trigger-relative timestamps are accepted. Use DC-coupled data to measure offsets and residual DC. Preserve the original capture and check its scaling, clipping, sample spacing and bandwidth before interpreting the report.

Choose three windows in capture time. The baseline, steady and shutdown windows include both endpoints and must be disjoint and in that order. The intervening samples strictly between baseline and steady form the startup window. Each window needs at least two samples and both bounds of each explicit window must lie inside the capture.

- Put `--baseline` before output starts and keep it representative of idle.
- Put `--steady` within stable playback and capture several complete tone cycles. For the Objective 3 tone, use dense sampling relative to the 1 ms period.
- Start `--shutdown` at the known stop event and extend it past the expected decay and quiet hold. If the timestamp is an estimate, record that uncertainty with the settle delay.

```sh
cargo run --offline --locked --quiet -p echolab-xtask -- measure-tone capture.csv \
  --baseline -0.030 -0.010 --steady 0.020 0.080 --shutdown 0.100 0.160 \
  --silence-v 0.002 --silence-hold-s 0.010 > report.json
```

The command uses illustrative window bounds and silence criteria. Choose and record the threshold and minimum hold for the run. The threshold is a per-channel absolute voltage deviation from that channel's baseline mean. Check that the baseline itself fits inside the specified threshold and review absolute DC separately. For a gain-setting comparison, keep the stimulus, load and scope settings fixed and run the analyzer for each capture. Record the image build, gain, volume, load, stimulus, acquisition settings and chosen windows alongside the original CSV and JSON.

## Read the report

- Each channel's windows give absolute mean DC, DC relative to baseline, sampled minimum and maximum relative to baseline, largest absolute excursion from baseline and its timestamp, peak-to-peak voltage and AC RMS about the window mean. These are sample statistics. Using complete cycles reduces the dependence of the steady mean and RMS on window phase. Startup and shutdown peaks include any tone present during those windows.
- Steady frequency comes from interpolated rising crossings of the steady mean. A crossing must be bracketed by excursions at least as large as the greater of the silence threshold and one tenth of the sampled peak-to-peak swing. The estimator uses at least three qualified crossings and reports `null` when the swing or crossing count is insufficient. The timestamp spacing is included for judging whether the capture resolves the waveform. Sparse sampling, aliasing or strong distortion can compromise the estimate.
- `right_minus_left_db` is 20 times the base-10 logarithm of right AC RMS divided by left AC RMS in the steady window, when both frequencies can be estimated. A negative value means the right channel measured lower. Compare the absolute amplitudes across runs to assess each channel's response to a gain change.
- The per-channel and stereo silence results use the uninterrupted quiet suffix through the last shutdown sample. Stereo requires both channels to be within the threshold at every sample in that suffix. When the suffix spans the requested hold, `settled_at_s` is its first sample and `settle_delay_s` is that time minus the requested shutdown start. Otherwise both fields are `null` and `quiet_tail_s` shows how much quiet time was observed at the end. Check `last_sample_s` and `max_sample_gap_s` when interpreting the hold. The result describes observed samples within the chosen window.

Malformed CSV and invalid windows or silence criteria produce a diagnostic on stderr and exit with status 2. A report can contain missing frequency estimates or an unconfirmed return to silence and still exit successfully.

## Verify offline

```sh
cargo test --offline --locked -p echolab-xtask -- measure_tone scope_wavs
```

The tests cover synthetic stereo analysis with unequal gains and DC offsets, channel frequencies and amplitudes, timestamp jitter, startup and shutdown transients, settling and quiet-hold behavior, malformed CSV and invalid windows or thresholds, the CLI, and the deterministic `scope-wavs` fixture's RIFF layout and PCM repetition.
