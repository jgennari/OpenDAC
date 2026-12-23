# v0.5.5 Thumb CAL loop fusion

The simulator's [Thumb interpreter](../../thumb/src/cpu/cal.rs) recognizes the Rice residual and LPC reconstruction loops emitted by the size-optimized v0.5.4 player build. A local byte scan of the Linux player ELF and the published raw player image found the same Rice and 4-, 8-, and 12-tap LPC patterns, including their outlined helper bodies. The previous inline and opt-level-3 Rice and dot-product signatures had no matches in either binary.

| Fused path | Guest instructions |
| --- | --- |
| Rice residual | 33 per sample, or 43 with a halfword refill |
| Narrow or wide outlined LPC dot product | 9 per multiply-accumulate, plus 2 for the taken exit when the budget allows |
| Narrow outlined LPC reconstruction | 68, 104, or 140 per sample for 4, 8, or 12 taps |

The Rice path preserves the guest's spill order when output aliases stack data. Byte refill, short input and loop exit fall through to the regular interpreter. The LPC matcher decodes each executed `BL`, checks the callee's instruction sequence, and follows the narrow advance helper's `B.W` to check its destination. Wide reconstruction uses the fused dot product and the regular interpreter for the shift and output checks. Narrow reconstruction checks the output bound and the store window before committing each sample.

The [CAL scheduler](../../sim/src/nano/mod.rs) supplies the remaining instruction budget. The fusions keep the existing CPU eligibility, asynchronous-event and memory gates, revalidate code on each entry, and restrict stores to ordinary high RAM below the executable mirror. Returned counts advance CAL time. The CPU retains the last guest instruction's cycle count.

Run `cargo test --locked -p opendac-thumb` for the [equivalence tests](../../thumb/src/cpu/cal/tests.rs). The fixtures relocate code and branch destinations and compare each fused result with the same number of interpreter steps, including registers, flags, PC, LR, RAM and cycles. They cover short budgets, invalid branches and helper bodies, refills, aliased buffers and spills, and rejected sample bounds. This verifies interpreter behavior and binary recognition. Playback speed and analog output were outside this check.
