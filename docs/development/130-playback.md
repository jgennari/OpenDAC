# v1.3.0 — executable modules during music playback

Branch `release/v1.3.0` starts at `ab0a0f1`. Use the
[verified v1.2 player](../verification/v120-nano.md) from `17156f2`
for comparisons. Only documentation changed through the branch point.
Preserve the complete trusted installation and both rollback slots.
Follow [deployment](../deploy.md) and [recovery](../recovery.md).
No experimental fixture is an installation image.

## Acceptance

Open Settings while a song plays, change wheel position, exit and reopen
it. Switch to the EQ editor and back without interrupting playback.
Demonstrate replacement using module identity, verified bytes, entry and
retirement evidence. Preserve playback, volume, power controls, settings,
catalog position and recovery even if a module cannot be loaded.
Keep both the standard 11 MiB container and historical imports supported.
A simulator-only proof is the first milestone. Shipping requires the
physical checks below.

## Constraints and decisions

- Keep interrupts, timing, refill, decoding, DSP, storage arbitration,
  validation, crash handling and Loader recovery resident. The
  [SIG1 path](120-dynamic.md) borrows the inactive music ring and cannot
  serve a screen while music plays. Keep that path functional.
- Study a 32 KiB candidate at `[0x03040000, 0x03048000)` in SYSRAM0.
  It sits above the companion and below the known relocated Loader.
  The [historical fetch experiment](cap-hardware.md) covers only part of
  this range. Existing [sentinels](../../sim/src/nano/session_tests.rs)
  cover the surrounding gap. Neither fact establishes safe ownership.
  Compare HIGHRAM0's upper 64 KiB only after checking Core A instruction
  fetch, worker contention, reset, clocks and aliasing. No bank is
  approved by this plan.
- Start with a Settings renderer using immutable scalar input, a bounded
  framebuffer and synchronous return. No retained pointers or IRQ calls.
  Preload while stopped to isolate execution cost. A single window cannot
  hold both renderers simultaneously. Do not enable playback-time swaps
  until loading can be interrupted safely.
- Start at 7,520 B main growth above reserve, 4,204 B extension, 4,024 B
  per decoder copy and 864 B foreground. Observed PSP margin is 976 B.
  Preserve the 4 KiB reserve, proof page, 5,066 music frames and linked
  guards. The 32 KiB resident growth goal requires another 25,248 B in
  main RX alone. Report actual deltas per region including stubs, shared
  callees, fallback, state and staging. Never add window size to savings.

## Work sequence

1. **Qualify placement.** Record linked ranges, known handoff accesses and
   lifetime conflicts. In Virtual Nano verify the entire candidate and
   neighbors during actual music, retired transitions and restart. Exercise
   Thumb fetch separately. Before any hardware execution, use a reversible
   probe with alias witnesses, clocks and stack checks and a proven exit.
   Stop at the first mismatch. Keep mandatory startup independent.
2. **Specify the module directory.** Design versioned build-paired entries
   with unique IDs, checked source and destination ranges, length, ABI,
   alignment, Thumb entry points and integrity. Reject duplicates, overlaps,
   stale pairs, unknown flags, nonzero padding and unsupported imports.
   Preserve legacy zero-tail and SIG1 decoding. Update packer, simulator,
   installer, replay and readback validation together. CRC is for damage
   detection only. Never accept user-supplied executable files.
3. **Prove rendering.** Compare every OLED byte with the existing renderer.
   Test simultaneous music and rendering with both cores active. Audit
   maximum service gaps and stack peaks. Retain a resident error screen.
   Compare links before removing either renderer. Require a net gain.
4. **Qualify loading.** Measure cold and warm open, single-sector transfer,
   copy, verification, instruction synchronization and release separately.
   The 44 ms SIG1 observation is no deadline guarantee. Admit work only
   against measured buffered audio and refill deadlines. Schedule bounded
   steps, service audio between them, cancel on seek, media loss, USB or
   shutdown. Internal playback shares SDMMC1. Serialize reads through the
   existing owner or defer. Never reopen or reset an active controller.
   Revoke stale entries and quarantine failed retirement.
5. **Integrate and qualify.** Run corruption and repeated A/B/A tests,
   SD and internal playback, gapless changes, wet high-rate EQ, USB
   transitions, cold boot and independent rollback. Require no new
   underruns, missed deadlines, PCM or display mismatches, guard changes
   or leaked ownership. Run `./scripts/check.sh` and the pinned
   `./scripts/build-dist.sh --verify --version v1.3.0` before bench use.
   Repeat browser timing on the Chrome build affected in v1.2. Record
   actual firmware hashes and private captures separately from replay.
   Keep [RAM and recovery #9](https://github.com/jgennari/OpenDAC/issues/9),
   [digital timing #10](https://github.com/jgennari/OpenDAC/issues/10)
   and [analog #11](https://github.com/jgennari/OpenDAC/issues/11) distinct.

Append evidence with commands, baseline, pass/fail and next decision.
Do not expand to a general plugin API or move decoders in this milestone.

## Placement experiments on 2027-01-02

Use the [placement audit](130-placement.md) for the address map and
baseline ELF digest. Reproduce from the repository root with `NANO_RX`
set to that sealed split ELF and `OPENDAC_LOADER_TEST_DATA` set to the
private directory described in [split replay](split-slot.md#exact-offline-loader-replay).
Export both variables. Keep private samples outside version control.

```sh
cargo test --offline --locked -p opendac-sim --lib core_a_replaces_full_playback_window
OPENDAC_LOADER_TEST_ELF="$NANO_RX" cargo test --offline --locked \
  -p opendac-xtask --lib exact_split_saved_loader_references -- --ignored
cargo test --offline --locked -p opendac-sim --lib -- --ignored \
  linked_music_preserves_sysram0_candidate \
  linked_music_usb_file_usb_dac_music_handoff linked_music_usb_file_internal_sd
```

- **Offline replay passed.** The test build checks accesses before
  trace filtering, including during Reset when trace collection is off.
  Neither saved sample touched the 56 KiB gap from companion end to
  Loader base through modeled reads, writes or sector destinations.
  This covers the replay entry through handoff and the linked startup
  gate, including four damaged-companion cases. Earlier boot, substituted
  routines and other Loader versions remain outside this result.
- **Virtual Core A passed.** Synthetic resident code wrote every word,
  synchronized instructions and called the window three times. The
  A/B/A calls returned 16,383, 49,149 and 16,383. Both surrounding
  regions retained their patterns. This fixture runs without music.
- **Linked Virtual Nano passed.** Each of two 96 kHz FLAC starts
  produced nonzero PCM in all 12 sampled intervals and advanced DMA.
  Every window word and one page per side retained its pattern through
  playback and retirement. Sampling cannot detect temporary writes
  restored between observations or prove bit-exact output.
- **Linked USB transitions passed.** Reserved words survived music,
  USB File, USB DAC and resumed music with both USB buffer modes and
  in the internal storage case. For both measured buffer modes, peak
  MSP was 112 B and peak PSP was 7,192 B in this test alone.

**Decision.** Continue with the split-layout candidate in simulation.
The next experiment is a preloaded Settings renderer running alongside
music. Compare the OLED and PCM streams against resident rendering
before introducing storage reads. Keep the window unallocated on
hardware. These tests establish neither concurrent executable use nor
additional resident headroom.

## Renderer sizing before extraction

On the baseline ELF, run `llvm-nm -S --demangle "$NANO_RX"` and inspect
the following symbols under `opendac::ui::display`. Sizes are individual
function bodies, excluding shared callees and data.

| Function | Address | Bytes | Bank |
| --- | --- | ---: | --- |
| settings | 0x03034488 | 584 | extension |
| settings_labels | 0x030347d8 | 380 | extension |
| peq::render | 0x030330f4 | 3,356 | extension |

All three together account for 4,320 B in the extension. Moving those
bodies alone frees zero main RX bytes. Use Settings to prove the
interface. Before shipping, identify which main RX functions can move
into the resulting extension space and compare both linked budgets.
Count any remaining resident copies. The [navigation path](../../src/ui/display.rs#L1302)
also calls `settings_labels`.

Keep the existing [pixel and service test](../../src/ui/display/parity.rs#L706)
as an oracle. It requires at least two audio service calls per tested
render. Split the renderer into bounded synchronous steps with resident
service between calls. Compare the longest gap as well as the call count.
An uninterrupted whole-frame call risks starving audio even when the
pixels match.
