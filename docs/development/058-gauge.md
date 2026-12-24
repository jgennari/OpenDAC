# v0.5.8 gauge model

[Factory trace and hardware checks](058-battery.md) · [Rust model and tests](../../src/battery.rs)

Feed `Gauge::observe` the current wrapping millisecond clock, USB B-valid and
GPIO2.3. Supply each completed 10-bit ADC conversion once. A missing conversion
keeps the previous reading until it expires. An invalid conversion discards it
immediately. A USB edge discards the previous supply's sample and counters, so
the first fresh battery reading after unplug seeds the battery level.

The model uses strict upper comparisons to seed bands and requires 16 consecutive
samples beyond the corresponding threshold plus or minus 20 scaled units to
move one band. The independent low warning starts at the 21st consecutive
reading below 3450 scaled units and clears on recovery. It produces display
state only.

The model uses a 2 s sample lifetime, 250 ms animation steps and 1 s full-check
intervals. These are OpenDAC timing choices pending stock cadence and bench
measurements. The charging table sets the animation floor on wrap. The timed
full check latches from GPIO2.3 or a fresh reading above 4200 scaled units and
resets on unplug.

## Factory scale and percentage

The installed 1.6.0 M0 module at slot offset `0xf8c` matched the [recorded code digest](../hardware/audio-bus.md). The SARADC handler at M0+0x153dc reads 0x400d0000 and stores a halfword in the channel cache at 0x03007c90 (+0x153ea). The accessor at +0x1546c returns that halfword. At +0x13f9c the gauge reads channel zero, doubles it, multiplies by 2500 and shifts right ten bits. On leaving charging, +0x13ec8 repeats a half-weight average ten times using that same cache. The two [threshold tables](058-battery.md#factory-gauge) contain ten little-endian halfwords at slot 0x2ce48. No per-unit coefficient or calibrated percentage lookup was found in this path.

The hardware calls `Gauge::factory_display`. OpenDAC assigns 0, 25, 50, 75 and 100 percent to the five thresholds in the selected table and linearly interpolates between adjacent anchors. The assignments are provisional. The estimate uses the scaled sample independently of the animated bars. With USB and a fresh reading it assumes charging until the full latch, capping the estimate at 99 percent until then. A missing or expired reading falls back to USB POWER or UNKNOWN. Unplug clears the latch.

The [USB observations](058-telemetry.md#hw-100-digital-observations) exceed the top charging anchor even under load. FULL can appear after the first check regardless of actual charge. Battery current, termination and usable capacity still need measurement. Replace the interpolation with measured capacity data when available. The percentage and icons never drive charging, power hold or shutdown.

Run `cargo test --offline --locked -p opendac battery::` for the host model tests.
