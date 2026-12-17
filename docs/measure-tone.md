# Measure a stereo tone from scope CSV

`measure_tone.py` analyzes a saved capture for [Objective 3](../ROADMAP.md#3-prove-controlled-analog-output--complete-for-live-bench-use). It uses Python 3 and the standard library. The verification below uses synthetic waveforms. Objective 4 carries forward electrical qualification and measurement of both channels. [Analog evidence](analog-evidence.md)

## Prepare the capture

Export or convert the waveform to a CSV with the header `time_s,left_v,right_v`. Each row holds one timestamp in seconds and simultaneous left and right samples in volts. Timestamps must be finite and strictly increasing. Negative trigger-relative timestamps are accepted. Use DC-coupled data to measure offsets and residual DC. Preserve the original capture and check its scaling, clipping, sample spacing and bandwidth before interpreting the report.

Choose three windows in capture time. The baseline, steady and shutdown windows include both endpoints and must be disjoint and in that order. The intervening samples strictly between baseline and steady form the startup window. Each window needs at least two samples and both bounds of each explicit window must lie inside the capture.

- Put `--baseline` before output starts and keep it representative of idle.
- Put `--steady` within stable playback and capture several complete tone cycles. For the Objective 3 tone, use dense sampling relative to the 1 ms period.
- Start `--shutdown` at the known stop event and extend it past the expected decay and quiet hold. If the timestamp is an estimate, record that uncertainty with the settle delay.

```sh
python3 -B scripts/measure_tone.py capture.csv \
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
python3 -B -m unittest discover -s scripts -p test_measure_tone.py -v
```

The tests cover a 1 kHz stereo signal with unequal gains and DC offsets, timestamp jitter, startup and shutdown spikes, a late excursion that breaks the quiet hold, a persistent shutdown offset, malformed input and the CLI.
