# EchoLab test signals

The [simulator](../sim/README.md) starts silent. **Set the Mac output volume low before pressing Play.** Digital levels do not establish an acoustic listening level. The owner confirmed Echo Nano HW 1.0.0 and SW 1.6.0 on the [About screen](standalone.md). These measurements describe generated PCM only. No Nano audio hardware was used.

## Preview and export

- **Space or the short button near the wheel** starts or stops the selected signal on macOS. Tones and waveforms continue while you tune. Noise and Stereo Check last two seconds. Sweeps last ten. Navigation, screen timeout and focus loss stop playback. The first input after blanking only wakes the display.
- **Bench Test** plays a 30-second sequence with a stage readout and progress on the OLED.
- [Headless export](../sim/README.md#headless-verification) writes a fresh, finite take at the current settings. Its compatibility alias `play` also only writes files for test signals.

The [macOS AudioQueue callback](../sim/src/queue.rs) fills three reusable stereo buffers of 480 frames each. The [stream renderer](../sim/src/stream.rs) uses the shared generator and reads the latest requested pitch once per block. The callback uses fixed storage, with no heap allocation, locks, logging or file I/O in the renderer. Playback divides each sample by four, limiting peaks to 819 counts (about −32 dBFS). macOS controls output routing, conversion and latency. The simulator leaves system volume unchanged.

Starts, stops and pitch changes use 10 ms fades. A pitch change crossfades the current oscillator into a fresh one. For sustained playback, an integer-Hz waveform repeats exactly after one second, so the renderer overlaps a new generator in phase at each second boundary. A stop drains the queued fade, with a 120 ms shutdown limit if output stalls.

Run `cargo test --offline --locked -p echolab-sim` to exercise a mock output, live pitch changes and finite playback against the shared generator. Tests and snapshot commands never open audio output.

## Exported WAV format and levels

All files use 48 kHz signed 16-bit little-endian PCM. Mono files contain one sample per frame. Stereo Check and Bench Test interleave left then right. Each take starts and ends at zero with 10 ms linear fades (480 frames each). Absolute sample values stay at or below 3,277, about −20 dBFS peak.

These are measured levels for complete takes including fades, using 32,768 as the full-scale reference for both peak and RMS. Oscillator measurements use 1 kHz. Levels can vary with frequency, especially near the top of the range. Stereo levels refer to each active channel.

| Signal | Duration | Peak (dBFS) | RMS (dBFS) |
|---|---:|---:|---:|
| Sine | 2 s | −20.00 | −23.04 |
| Square | 2 s | −20.00 | −20.21 |
| Triangle | 2 s | −20.00 | −24.79 |
| Saw | 2 s | −20.37 | −25.08 |
| White noise | 2 s | −20.00 | −24.79 |
| Pink noise | 2 s | −23.93 | −36.13 |
| Brown noise | 2 s | −25.21 | −32.75 |
| Linear sweep | 10 s | −20.00 | −23.02 |
| Log sweep | 10 s | −20.00 | −23.01 |
| Stereo Check | 2 s | −20.00 | −23.04 |

## Uses and limits

- **Waveforms** share the 20–20,000 Hz integer setting. Square and saw use two-sample polynomial step correction to reduce aliasing. Harmonics above 24 kHz can still fold into the audible band, and high fundamentals leave few samples per cycle. Use sine for single-frequency measurements.
- **Noise** repeats the same seeded sequence on each export. White uses uniform pseudorandom samples. Pink combines staggered noise sources with a white component. Brown uses a leaky integrator with a corner near 15 Hz and smooth peak compression. Approximate power density slopes are 0, −3 and −6 dB per octave respectively. The tests compare bands between 187.5 Hz and 6 kHz. Short takes, filter roll-off and random variation limit precision.
- **Sweeps** use a continuous sine phase from 20 Hz to 20 kHz. Linear adds equal Hz per second. Log spans three decades at equal time per decade. The fades attenuate both endpoints.
- **Stereo Check** uses a fixed 1 kHz sine. Left and Right silence the opposite channel. In Phase duplicates the signal. Invert R negates the right channel, so adding the two PCM channels cancels exactly. This checks relative polarity. It cannot establish absolute acoustic polarity.

## Shared renderer

The [generator](../src/signal.rs) runs without a heap or the standard library. Construct one `Generator` per take and call `render` repeatedly with caller-owned stereo frame slices. Mono sources duplicate the sample into both slots. Write only the first slot for mono WAVs. `Signal::frames()` gives the exact length and further output is silent. Invalid oscillator frequencies return `None`. The original `Tone::render` remains a continuous mono oscillator without fades, including in the raw [tone example](../examples/tone.rs).

Run `cargo test --locked -p echolab --test dsp -- --nocapture` for measured levels, slopes and continuity checks. The offline Cortex-M3 startup proof exercises the original tone and home display. It does not measure real-time DSP performance or drive an audio device.
