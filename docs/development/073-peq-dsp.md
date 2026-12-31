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

The measurements use an isolated `thumbv7m-none-eabi` Rust 1.96.0 build with
`opt-level = "s"` and panic abort. A bare entry point prepares ten +3.5 dB,
Q 10 peaks at 20 Hz through 10,240 Hz in octave steps and processes 256
stereo frames twice at 96 kHz, first on fade-in and then at steady state.
The OpenDAC Thumb interpreter counts cycles and instructions between memory
markers. These counts cover the kernel and soft-float preparation without
decode, I/O contention, interrupts or board timing. At the Nano system
core's 48 MHz clock, a 256-frame block at 96 kHz allows 128,000 total cycles.

| Operation | Modeled cycles | Instructions |
| --- | ---: | ---: |
| 256 frames, fade-in | 602,505 | 370,228 |
| 256 frames, settled | 600,203 | 368,693 |
| Worst observed preparation poll | 31,169 | 19,717 |
| One combined response point | 31,492 | 20,013 |

The isolated binary used 20,132 bytes of Thumb text and 1,360 bytes of
read-only data, including the probe and soft-float runtime.

The isolated kernel exceeds the 96 kHz Core A budget by about 4.7 times
before decode or transport. The preparation example took 1,444 polls.
Scheduling must account for per-poll and graph costs as well as total
preparation latency. Audio qualification requires a different execution
budget or a faster kernel. No integrated player, hardware deadline or
analog claim follows from this experiment.
