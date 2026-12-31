# Parametric EQ profiles and text import

The shared `opendac::peq` module defines ten ordered slots with independent
enable flags. Each slot stores whole Hz, gain in tenths of a decibel and Q
in hundredths. Preamp is in tenths of a decibel. Validate the complete
profile at the output sample rate with `Profile::valid`, including after a
rate change. Every slot must be within range and strictly below Nyquist,
including disabled slots. A new profile starts with ten disabled Peak slots
at 1,000 Hz, 0 dB, Q 1.00 and zero preamp.

## Built-ins

Unlisted slots are disabled. Shelf frequencies are the midpoint of the
transition in dB. Shelf Q is the biquad Q used in
`alpha = sin(2π Fc / sample_rate) / (2 Q)`, and it is passed directly to the
shelf design. It is independent of the slope in dB per octave.

| Profile | Enabled bands (Hz, dB, Q) | Preamp (dB) |
| --- | --- | ---: |
| Flat | None | 0 |
| Bass Boost | Low Shelf (120, +4.0, 0.70) | −5.0 |
| Bass Reduction | Low Shelf (120, −4.0, 0.70) | 0 |
| Vocal | Peak (1800, +3.0, 1.00) | −4.0 |
| Treble Reduction | High Shelf (4500, −4.0, 0.70) | 0 |
| Warm | Low Shelf (180, +2.5, 0.70), High Shelf (4500, −2.0, 0.70) | −3.5 |
| V-Shaped | Low Shelf (120, +4.0, 0.70), High Shelf (4500, +3.5, 0.70) | −8.5 |

## Import syntax

Start from a parametric text export from Squiglink, AutoEQ or Equalizer APO.
This subset accepts UTF-8 with an optional BOM, LF or CRLF line endings,
ASCII whitespace between tokens and comments from `#` to the end of a line.
Use the command names and filter codes shown below. Parameter labels and
units are ASCII case-insensitive.

```text
Preamp: -5.9 dB
Filter 1: ON LSC Fc 105.0 Hz Gain +4.7 dB Q 0.70
Filter 2: OFF PK Fc 330 Hz Gain -4 dB Q 1.10
Filter 3: ON HSC Fc 6500 Hz Gain -3.0 dB Q 0.70
```

- Use `PK` or `PEQ` for Peak. Use `LSC` or `HSC` for a center-frequency
  shelf with explicit Q. The syntax for these shelves follows the
  [Equalizer APO filter reference](https://sourceforge.net/p/equalizerapo/wiki/Configuration%20reference/#filter).
  A slope, a default Q, an unqualified `LS` or `HS`, or a corner-frequency
  shelf is ambiguous for this profile format and is rejected.
- Number slots in increasing order from 1 to 10. `Filter:` uses the next
  slot. Omitted slots stay neutral. `OFF` takes the same parameters as
  `ON` and counts toward the limit.
- Use 20–20,000 Hz in whole Hz below output Nyquist, −12.0 to +12.0 dB
  band gain, 0.10–10.00 Q and −24.0 to +12.0 dB preamp. Decimal notation
  requires digits before the point and, when a point is present, after it.
  Extra trailing zeros are exact and accepted. A nonzero digit beyond
  supported precision causes rejection. Use a single preamp command.
- Other commands, such as `Channel`, `Include` and `GraphicEQ`, cause
  rejection.

Call `opendac::peq::import::parse` with the source path, original bytes and
output rate. The parser borrows the source and performs no allocation. It
returns the first error with the file, one-based line, slot when known and
structured reason. An invalid implicit neutral slot is reported by slot
alone. Keep the original bytes and preserve the prior sound on failure.
A successful `MissingPreamp` contains only the bands. Obtain a preamp
choice before constructing, validating and applying the profile.

Run the profile and importer tests with
`cargo test --offline --locked -p opendac --lib peq`.
