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
Q 10 peaks at 20 Hz through 10,240 Hz in octave steps and processes two
256-frame blocks at 96 kHz. The interpreter counts cycles and instructions
between memory markers surrounding each `Engine::process` call. The host
compares every output sample and both clip counts with the portable engine.
Section checks on the interpreted target compare every sample, both final
delay words, and the clip count against a direct Rust reference. They cover
both channels, all three shifts, rail and rounding boundaries, empty and
partitioned blocks, and deterministic random input and states.

| Block | Prior Rust modeled cycles/frame | Thumb modeled cycles/frame | Thumb instructions/block |
| --- | ---: | ---: | ---: |
| Fade-in | 2,353.54 | 811.91 | 121,468 |
| Settled | 2,344.54 | 802.93 | 119,935 |

The Thumb path takes 205,549 modeled cycles for the settled block, down from
600,203. The counts include input scaling, the ten filters and final PCM gain.
They exclude preparation, decode, transport, interrupts and board timing. At
96 kHz, the Nano's 48 MHz Core A budget is 500 cycles per frame before other
work. These are isolated interpreter results. CAL integration and hardware
timing remain unverified.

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
