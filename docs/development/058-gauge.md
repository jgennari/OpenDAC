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

Hardware uses `Gauge::display`, which shows USB power when attached and omits
percentages. `display_with_evidence` accepts an injected percentage for a fresh
reading and independent confirmation of active charging or termination for the
current USB connection. Full also requires the model's full latch. The model
stores no calibration curve and uses 20 bytes of state.

Run `cargo test --offline --locked -p opendac battery::` for the host model tests.
