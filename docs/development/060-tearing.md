# v0.6.0 Nano frequency editor OLED refresh

The operator reported that frequency digits tore while retuning the live
48 kHz sine on battery. The digit glyph spans two eight-row OLED pages.
The native playback renderer already compared changed pages and passed the
same staging policy to the OLED driver as the idle renderer. That policy
allowed hidden-bank writes for Home, Settings and Library. The sine editor
used sparse writes to the visible bank, so parts of the old and new digits
could appear together between data packets.

During live playback, the frequency editors (Sine Tone, Notes and waveform
tuning) now use the same policy as [Settings](oled-navigation.md) and
[Home and Library](../panel-bus.md). When multiple pages change, the driver
writes all four pages to the hidden bank and switches the display start line
in one command. A single changed page still uses the visible bank. The
staged playback burst increased from two to three steps per foreground pass
to reduce display latency. Audio service still runs every 14 low-clock GPIO
writes, including during the bank switch. Now Playing and Bench telemetry
continue on the sparse path.

## Replay

Run from the repository root. To reproduce the failure on the base firmware,
first build at `79cf62d` and save its linked ELF. Run the new regression against
that saved ELF by setting `NANO_RX` to its absolute path. For the fix, build and
run these checks with the local player ELF. FLAC navigation requires the
`flac` CLI.

```sh
./scripts/player.sh build
export NANO_RX="$(./scripts/player.sh path)"
shasum -a 256 "$NANO_RX"
cargo run --offline --locked --release -p opendac-xtask -- verify-memory "$NANO_RX" --profile player
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  -- --ignored --nocapture live_sine_frequency_refresh flac_navigation_latency
cargo test --offline --locked --release -p opendac-sim --test lifecycle \
  linked_live_tone_controls_and_volume_limit -- --ignored --nocapture
./scripts/check.sh
```

The sine replay uses two isolated virtual GPIO detents and samples the OLED model at
roughly 0.25 ms intervals. The model commits data packets decoded from
firmware GPIO writes and applies start-line commands. Each sampled image
must be the old frame or the complete new one. The test also checks for a
completed display update within 220 ms and continuous 48 kHz digital I²S
with signal in every complete 5 ms window during both edits.

On the base firmware, the replay sampled a mixed 440/441 Hz frame 84.50 ms
after the first detent. With hidden-bank staging, the complete 441 Hz frame
first appeared at 163.25 ms and the return to 440 Hz at 148.50 ms. The
replay found only complete frames and captured 7,836 and 7,128 continuous
stereo I²S frames respectively during those edits.

The existing live-tone lifecycle replay passed. With two steps per pass,
the staging change missed the existing 225 ms playing FLAC rocker deadline.
With three steps, the FLAC navigation replay passed, including rocker updates
at 214.00 ms during playback and 197.25 ms during pause. Both FLAC runs had
continuous I²S cadence, zero faults and zero underruns.

The linked memory gate passed. Low RX has 5,628 bytes free before the high
page (5,652 on the base ELF, 4,096 required). The verification ELF has
SHA-256 `4f7e242a1561d61257c3b242595b0f8630b6846aba59967ab37460fead316b9c`.

The model does not simulate OLED scanout or physical detent timing. The
operator's report of sometimes needing two clicks remains open. Physical
panel appearance, latency and analog output have yet to be verified with
this change.
