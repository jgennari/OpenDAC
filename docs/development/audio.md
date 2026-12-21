# OpenDAC test signals

The [emulator](../../sim/README.md) starts silent. **Set the Mac output volume low before pressing Play.** Digital levels do not establish an acoustic listening level. The owner confirmed Echo Nano HW 1.0.0 and SW 1.6.0 on the [About screen](../history/standalone.md). These measurements describe generated PCM only. No Nano audio hardware was used.

## Emulated playback

Press **Space** or the short button near the wheel to send Play to the firmware. The [host audio bridge](../../sim/src/nano_sound.rs) attenuates the guest’s stereo I²S samples by a factor of four. Losing focus mutes output. The firmware controls playback duration and display updates.

## Reference PCM levels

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
- **Noise** repeats the same seeded sequence on each take. White uses uniform pseudorandom samples. Pink combines staggered noise sources with a white component. Brown uses a leaky integrator with a corner near 15 Hz and smooth peak compression. Approximate power density slopes are 0, −3 and −6 dB per octave respectively. The tests compare bands between 187.5 Hz and 6 kHz. Short takes, filter roll-off and random variation limit precision.
- **Sweeps** use a continuous sine phase from 20 Hz to 20 kHz. Linear adds equal Hz per second. Log spans three decades at equal time per decade. The fades attenuate both endpoints.
- **Stereo Check** uses a fixed 1 kHz sine. Left and Right silence the opposite channel. In Phase duplicates the signal. Invert R negates the right channel, so adding the two PCM channels cancels exactly. This checks relative polarity. It cannot establish absolute acoustic polarity.

## Shared renderer

The [generator](../../src/signal.rs) runs without a heap or the standard library. Construct one `Generator` per take and call `render` repeatedly with caller-owned stereo frame slices. Mono sources duplicate the sample into both slots. Write only the first slot for mono WAVs. `Signal::frames()` gives the exact length and further output is silent. Invalid oscillator frequencies return `None`. The original `Tone::render` remains a continuous mono oscillator without fades, including in the raw [tone example](../../examples/tone.rs).

Run `cargo test --locked -p opendac --test dsp -- --nocapture` for measured levels, slopes and continuity checks. The offline Cortex-M3 startup proof exercises the original tone and home display. It does not measure real-time DSP performance or drive an audio device.
