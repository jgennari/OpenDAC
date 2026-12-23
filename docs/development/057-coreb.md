# Core B mirror size for v0.5.7

Keep the 188 KiB Core B mirror for v0.5.7. A smaller copy saved 5,360 bytes
of staged RAM in the experimental link and saved zero bytes in the 192 KiB
player image. The experiment passed the targeted simulator replays. The
[offline memory verifier](../../xtask/src/memory.rs) rejected the experiment
because the qualified source span ends at the startup proof page.

## Linked measurements

Both builds used the standard [player recipe](../firmware/player-build.md)
at `c0756aebd8281ee2b8419f6035c2584414e921ca` with Rust 1.96.0. The
experimental build changed only `__cal_rx_limit` in
[`board/player.ld`](../../board/player.ld) to `ALIGN(., 4)` immediately
after `.ARM.exidx`. The experiment preserved the mirror base, the
page-aligned relocation delta and the relative positions of the vectors,
code, constants and exception index.

| Measurement | Standard | Experiment | Savings |
| --- | ---: | ---: | ---: |
| Core B mirror bytes | 192,512 | 187,152 | 5,360 |
| Core B mirror span | `0x01030000..0x0105f000` | `0x01030000..0x0105db10` | |
| Bytes above the copy to HIGHRAM1 end | 4,096 | 9,456 | |
| Core A load segment bytes | 196,608 | 196,608 | 0 |
| ELF file bytes | 364,812 | 364,812 | 0 |

The omitted source interval `0x0307db10..0x0307f000` contained only
zero padding in the standard ELF. The startup proof stayed at
`0x0307f000..0x03080000` in both links. The load segments differed in
two byte values after linking. Each full pass over the mirror can skip
1,340 words at the experimental extent.

The experiment also moves the SRAM alias and readback probe to the end of
the shorter span. A production change needs the [memory verifier's layout
contract](../../xtask/src/memory.rs) and the
[shared layout bounds](../../src/nano_layout/mod.rs) to agree with the
linker. It also needs a guard against future allocated sections landing
outside the copied range. Bench qualification would need to exercise the
moved probe and establish ownership of the reclaimed tail across Loader
handoff and warm reset. The measurements above describe this link and
allocate zero additional bytes to the production RAM budget.

## Linked simulator evidence

The [dual-core replays](../../sim/tests/dual_core.rs) exercised both ELFs.

| Case | Observed result |
| --- | --- |
| Undefined instruction at mirrored CAL reset entry | Startup fault 8, hardware detail 14, Core B retired |
| CAL reset entry parks before acknowledging | Startup fault 8, timeout detail 15, Core B retired |
| FLAC metadata intact with a corrupt first frame sync byte | Decode fault 21, Core B retired |
| Valid FLAC at 48, 88.2 and 96 kHz and MP3 at 44.1 kHz | PCM matched the pinned references and EOF cleanup completed |

The three fault cases also checked silent I²S, zero credited source frames,
idle SD, stopped TX and DMA, muted codec and successful shutdown. The
[linked CAL panic test](../../sim/src/nano/crash_tests.rs) separately
stepped the real panic and fault shims during playback and checked the
software latch and retirement on both links. These are digital simulator
results. Physical SRAM, Loader handoff and analog output are outside this
experiment.

Build the standard ELF with `./scripts/player.sh build` and save it before
rebuilding with the temporary linker change described above. Inspect the
section addresses and linker symbols with `llvm-objdump -h -p -t`. Run
these replays with `NANO_RX` set to the absolute path of each saved ELF.

```sh
cargo test --offline --locked --release -p opendac-sim --test dual_core -- \
  --ignored linked_core_b_ linked_direct_flac_pulse_48k_matches_reference \
  linked_direct_mp3_44k1_matches_reference linked_irq_high_rate_flac_96k_and_88k2_match_reference
cargo test --offline --locked --release -p opendac-sim --lib \
  linked_crash_cal_panic_notifies_core_a_without_touching_core_a_state -- --ignored
cargo run --offline --locked -p opendac-xtask -- verify-memory "$NANO_RX" --profile player
```
