# v0.6.0 linked PCM deadline regression

The [linked player profile tests](../../sim/tests/dual_core.rs) run the
supplied `audio-engine-output-irq` release ELF. The positive case starts
96 kHz FLAC playback and waits for both nonzero I²S samples and credited
source frames before EOF. It reads a live PRF1 missed-deadline count of zero.

The [rollover test harness](../../sim/src/nano/bus/replay.rs) then holds
Core A foreground for a 60 ms modeled window. The simulator still advances
time, DMA and I²S, and allows interrupt delivery and Core B scheduling.
The linked DMA consumes the published PCM while foreground cannot refill it.
The model observes one foreground hold and an empty-FIFO underrun. NTV1
independently reports output fault 24, one underflow, and IRQ detail 10
(`Starved`) before all source frames have been credited. PRF1 reports
exactly one missed deadline and returns the same profile on a second read
after another execution slice.

The same filter covers clean playback through EOF and the DMA bus-error
control. The bus error produces DMA detail 4 and leaves the PRF1 missed
count at zero on both reads.

```sh
NANO_RX=/Users/joey/Source/EchoLab/target/player/thumbv7m-none-eabi/release/player \
  cargo test --offline --locked --release -p opendac-sim --test dual_core linked_player_profile -- --ignored
```

All three profile tests passed with the supplied ELF. The existing linked
rollover and restart test also passed. This covers modeled PCM starvation
and retention across USB reads.
The supplied ELF still reported the storage-cleanup phase after this fault
during the test run. The test does not qualify fault cleanup, timing margin
on hardware, or physical digital or analog output.
