# PEQ filter engine

The engine processes interleaved stereo frames in place as `[[i32; 2]]` with
signed, left-justified PCM. `Engine::new()` and a settled neutral bypass pass
every PCM bit through unchanged. The engine shares coefficients and keeps
independent per-band delay histories for left and right. Each section uses
transposed direct form II with 28–30 coefficient fraction bits, signed
64-bit accumulators and error feedback for the discarded fraction. Preparation
selects an input shift from the largest measured gain of any cascade prefix.
This trades precision for transient capacity in profiles with large boosts.

## Preparation, rendering and graph queries

- Start a revision with `Preparation::new(&profile, output_rate)`. Validate all
  ten slots regardless of enable. Each `poll()` designs at most one section,
  sets up one section for one sweep half, or evaluates one cascade frequency.
  Drop pending work when its revision is obsolete.
  The last poll returns a complete `Prepared`. `Prepared::new` runs the same
  work synchronously and is suitable for tests and offline use.
- Hand the completed revision to `Engine::configure` between PCM blocks.
  A level-only edit ramps over 256 frames. A filter edit fades out over 256
  frames, switches at zero and fades back over 256 frames. The single-bank
  transition has a brief level dip and avoids running two cascades. The newest
  revision wins during a transition. Acknowledge it once `Engine::settled()`
  returns true. Reset histories and telemetry with `Engine::reset` at track
  and rate boundaries.
- Call `Prepared::response_db(hz)` for one graph point before preamp.
  `band_response_db` evaluates the stored shape of an isolated slot, including
  disabled slots. Shelf Q controls damping with the same
  `alpha = sin(w0)/(2*Q)` as Peak. Shelf gain reaches its specified asymptote
  independently of Q, which may introduce a resonant overshoot.
- A single active section finishes in two polls. Its quantized power is a
  ratio of quadratics in each half of the spectrum. Checking the endpoints and
  the stationary points captures the peak, including overshoot from resonant
  shelf cuts. The 48 kHz Bass Reduction preset requires no sweep.
- Multiple sections use a sorted grid of logarithmic edge points, band
  shoulders and quantized section extrema. The sweep refines candidate maxima
  of the cascade and its prefixes in the same coordinates as the power
  calculation. It caches the section terms and evaluates each sample without
  trigonometry. The cascade estimate includes a 0.0015 dB sweep allowance, and
  the required attenuation adds 1 dB and rounds up to the next tenth. Studio
  01 estimates approximately +4.869 dB and requires 5.9 dB attenuation.
- Use `Prepared::BYPASS.with_preamp(approved_trim)` for a dry path retaining
  attenuation. Approval, Auto policy and SKIP belong to the caller. A
  sinusoidal sweep estimates gain and cannot bound every transient. Use
  `take_clips()` for independent counts of PCM saturation and internal
  stage overload. The dry path or reset can clear prior warning state at
  the caller.

## Numerical checks

```sh
CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac --lib peq -- --nocapture
```

The response reference evaluates prewarped analog transfer functions directly.
The PCM reference independently applies a bilinear substitution and processes
with double-precision delay states. The response sweep includes Studio 01,
shelved and high-Q edge cases, and an intentionally unsafe stack of ten
+12 dB peaks at 20 Hz. PCM compares the Studio and edge profiles using an
impulse, silence, bass and treble tones and deterministic noise. Error is
expressed relative to one full-scale PCM amplitude.

| Rate | Maximum PCM error (FS) | Maximum response error | Maximum peak error |
| --- | ---: | ---: | ---: |
| 44.1 kHz | 0.00000707 | 0.010505 dB | 0.001548 dB |
| 48 kHz | 0.00000691 | 0.018910 dB | 0.001531 dB |
| 88.2 kHz | 0.00000629 | 0.162496 dB | 0.001488 dB |
| 96 kHz | 0.00000641 | 0.099312 dB | 0.002818 dB |

An independent double-precision sweep of the quantized coefficients checks the
cascade peak, attenuation and prefix capacity. It includes clustered treble
shelves and neighboring high-Q peaks and cuts near DC. Across the four rates,
the Studio 01, mixed edge, close-peak and ten-octave fixtures take 91–230 total
polls and at most 198 frequency samples. Each half has at most 88 grid points
and each interior grid point can trigger up to 11 more samples. This bounds
the work but leaves the multi-section peak a sampled estimate.

Tests also cover shelf endpoint gains, exact bypass, channel isolation,
measured PCM clips, coalescing and block partition invariance.

## Isolated Thumb feasibility

The `thumbv7m-none-eabi` engine dispatches each channel block to a
28-, 29- or 30-bit Cortex-M3 kernel. The inner loop holds the five coefficients
and both 64-bit delays in registers and uses `SMLAL` for full signed products.
It folds the rounding bias into the first delay for the duration of the call.
The low bits of the biased accumulator then supply the error feedback for the
next sample. The saturation path clears the error feedback and counts each
clamped sample. The wrapper exposes a safe slice API and the original Rust
block runs on other targets.

Run the isolated probe from the repository root with Rust 1.96.0, the
`thumbv7m-none-eabi` target and `llvm-tools-preview` installed. Cargo must
have its dependencies cached for the offline build.

```sh
./scripts/measure-peq-thumb.sh
```

The probe uses `opt-level = "s"` and panic abort. It prepares ten +3.5 dB,
Q 10 peaks at 20 Hz through 10,240 Hz in octave steps at 96 kHz. It processes
two 256-frame blocks per gain, using 0 dB and −6 dB output trim. The first
block fades in and the second is settled. The interpreter counts cycles and
instructions between markers around each `Engine::process` call.

The host compares every sample and both clip counts with the portable engine.
Section checks compare PCM, both final delay words and clip counts against a
direct Rust reference across both channels, all three coefficient precisions,
rail and rounding boundaries, all four block-length residues, empty blocks and
deterministic random input and states. A separate settled-output reference
checks signed PCM saturation and rounding, including zero output shift and
maximum positive Q29 trim.

The Thumb kernel handles four consecutive samples per loop. A high-word test
accepts an inner interval and defers the exact symmetric rail checks for
values outside it. The settled output pass hoists gain selection out of the
sample loop. At unity it restores the PCM with a checked left shift. For other
gains it keeps the rounded product and uses a signed narrowing check to detect
clipping. Both cases retain the saturating clip counters.

The table uses CAL modeled cycles per stereo frame. Both gain settings had
the same fade-in count. Each run used the same probe and Rust 1.96.0 on
`aarch64-apple-darwin`. To reproduce the comparison in a disposable checkout,
keep the current probe and select the baseline or current versions of
`peq-kernel/src/block.s` and `src/peq/dsp.rs` for each row. The baseline
versions are from commit `bdb7975717c5b85c355bed8067dc179f63aed11e`.

| Version | Fade-in | Settled at 0 dB | Settled at −6 dB |
| --- | ---: | ---: | ---: |
| Baseline Thumb | 811.90 | 802.92 | 802.92 |
| Updated kernel only | 707.76 | 698.78 | 698.78 |
| Updated output only | 761.77 | 686.73 | 722.76 |
| Updated kernel and output | 657.63 | 582.59 | 618.62 |
| Combined reduction | 19.0% | 27.4% | 23.0% |

The original portable Rust render took 2,344.54 modeled cycles per settled
frame in the unity fixture. The four-sample unroll grows the three assembly
routine bodies from 140 to 454 bytes each.

At 96 kHz the Nano's 48 MHz Core A budget is 500 cycles per frame before
other work. The probe covers input scaling, the ten filters and final PCM
gain. Preparation, decode, transport, interrupts and board timing are
outside the measured region. The integrated player renders on CAL.
See the [linked and physical playback results](../verification/v073-peq.md)
for end-to-end timing and remaining qualification work.

For preparation timing, a temporary copy of the probe placed markers around
each `Preparation::poll` and ran the same fixtures on both revisions. Totals
sum the modeled cycles between poll markers. They exclude foreground
scheduling, I/O and hardware timing.

| Fixture | Prior polls | Current polls | Prior cycles | Current cycles | Worst current poll |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bass Reduction, 48 kHz | 1,606 | 2 | 12,423,668 | 51,258 | 27,689 |
| Ten octave-spaced peaks, 96 kHz | 1,444 | 230 | 38,462,254 | 3,319,776 | 32,157 |

The worst prior poll for the ten-peak fixture was 31,169 modeled cycles.
Scheduling must still budget for a poll of that order.
