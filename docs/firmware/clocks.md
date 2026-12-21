# Workload clock policy

[The offline model](../../board/src/clocks.rs) selects the minimum capacity for idle, interactive work, qualified playback, or baseline operation. Baseline is the caller's confirmed stock-equivalent operating configuration for the supported workload. Treat pending storage, uncharacterized audio, and low refill margin as baseline demand. Playback qualification covers concurrent UI work, decode, effects and refill, including their worst-case costs. A codec name or a pause flag alone conveys too little.

`plan` takes the established profile, demand, and constraints. A reduction requires a qualified direct path and a qualified return to baseline. When the current profile covers demand, missing qualification keeps it in use. Otherwise the model requests a qualified baseline path if available or blocks new work. Unknown current state blocks admission until the caller has re-established timing. Continue servicing committed work on a blocked decision.

All changes wait for storage completion and a verified quiet audio path. Keep the current clock while audio can still reach the output, including pause with the transport clocking and the final DMA/FIFO drain. To start qualified playback at reduced clocks, finish the change before priming and starting I²S. If an unqualified stream or effect is requested midstream, keep servicing the current stream and defer the new workload until a safe boundary. If refill margin deteriorates during playback, prioritize committed audio and use the player's stop policy if necessary. The clock model cannot recover an underrun.

A `Transition` accepts confirmations in order.

1. `ConfirmBoundary` reserves the quiet window and rechecks work, audio and deadline constraints. Serialize changes and hold new clock-dependent work until verification.
2. `ApplyPath` represents applying an externally qualified sequence and confirming stability. Qualification covers intermediate mux/divider settings, lock and readback, peripheral limits, and failure recovery.
3. `VerifyTiming` confirms dependent timing and publishes the destination. Re-establish the timebase and deadlines for input, storage and watchdog before admitting work. If apply or verification fails, discard the plan and treat the current profile as unknown until separately verified recovery.

## Evidence and prerequisites

- **Installed 1.6.0.** In the [digest-verified slot](../history/image.md#read-only-installed-reference), file offset `0x27280` (M0 VA `0x030762f4`) contains 36 rows of seven little-endian words. M0+1ae14 loads that table and +1ae18–1ae8e sums six fields for selected bits. +1ae90–1af36 generally floors and caps those sums with rows 1 and 35. Bit 0 takes a special path that skips the floors. Row 1 has four 96,000,000 fields and two zero fields. Rows 5 and 6 have 300,000,000 in both final fields and row 9 has 450,000,000 in both. These are request values, not measured outputs. +1adca calls the SysTick setup helper after the clock configuration path. The [panel delay](../hardware/board-map.md), [watchdog](power.md#idle-and-watchdog), [SD](sd.md), and [audio](../hardware/audio-hardware.md#from-pcm-to-the-transmit-fifo) traces show why peripheral timing matters.
- **Nanite extrapolation.** [The patch](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/patches/power_clocks.patch) describes additive requests in newer firmware, with a V1.7.0 comparison and smaller V3.0.0 MP3 requests. It replaces selected per-codec rows and leaves the heavy APE, high-rate OGG and DSD rows untouched. EQ still adds demand. Its stated 144, 240 and 288 MHz decode-core results are simulated solver outputs. The model borrows workload-dependent capacity and conservative handling of unknown cost. Nanite addresses, frequencies and results do not establish safe 1.6.0 settings.
- **Before any hardware implementation.** Verify the loader starting state and clock-tree ownership, including the actual I²S MCLK, SCLK and LRCK sources and timing, codec mute and readiness, DMA completion and FIFO drain. Qualify every directed path against lock/settle time, bus and peripheral limits, watchdog and timebase behavior, and recovery after failed changes. Establish refill headroom across the supported streams, concurrent UI/storage and effects. The model contains no frequency targets or hardware accesses. Energy use and uninterrupted output have no measurements here.

```sh
cargo test --offline --locked -p echolab-board --lib clocks::
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```
