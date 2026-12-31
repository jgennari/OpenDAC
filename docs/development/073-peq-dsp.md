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
  ten slots regardless of enable. Each `poll()` call designs at most one slot
  or evaluates one frequency. Drop pending work when its revision is obsolete.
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
- The headroom estimate samples the applied quantized cascade from DC through
  Nyquist. Uniform, logarithmic edge and band-centered grids bracket local
  maxima for golden-section refinement. The estimate adds 1 dB of reserve and
  rounds the required attenuation up to the next tenth. The Studio 01
  fixture produces approximately +4.868 dB and requires 5.9 dB attenuation.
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
| 44.1 kHz | 0.00000707 | 0.010505 dB | 0.000051 dB |
| 48 kHz | 0.00000691 | 0.018910 dB | 0.000047 dB |
| 88.2 kHz | 0.00000629 | 0.162496 dB | 0.000098 dB |
| 96 kHz | 0.00000641 | 0.099312 dB | 0.001318 dB |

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

In the original isolated probe, preparation took 1,444 polls. The worst
observed poll took 31,169 modeled cycles and one combined response point
took 31,492. Scheduling must account for per-poll and graph costs as well as
total preparation latency.
