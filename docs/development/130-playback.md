# v1.3.0 — executable modules during music playback

Branch `release/v1.3.0` starts at `ab0a0f1`. Use the
[verified v1.2 player](../verification/v120-nano.md) from `17156f2`
for comparisons. Only documentation changed through the branch point.
Preserve the complete trusted installation and both rollback slots.
Follow [deployment](../deploy.md) and [recovery](../recovery.md).
No experimental fixture is an installation image.

## Current status

The [Nano qualification record](../verification/v130-nano.md) covers
the verified v1.3 build, physical SD and internal swaps and rollback.
Use [current placement](#current-placement-and-recovery) for planning.
The dated experiments below retain intermediate results, including
superseded placement and first-link costs.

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

## First integrated playback build (6970e2d)

**Simulator candidate only. Do not install.** Build the player with
`./scripts/with-mp3-toolchain.sh ./scripts/player.sh build` and set
`NANO_RX` to the absolute ELF path from `./scripts/player.sh path`.
Run `cargo test --offline --locked -p opendac-sim --test nano_endurance playback_screen_replacement -- --ignored --nocapture`.
The [renderer build](../../scripts/signal-overlay.sh) links each image
twice and audits its ELF. Both entries run at 0x03040021. The
[resident directory](../../src/playback_store.rs) begins with ODPLY130,
then the Settings and EQ headers, each immediately followed by its own
CRC32 over the declared bytes. The fixed 32-byte PLY1 header has eight
little-endian words for magic, ABI, ID, length, Thumb entry offset, slot
byte offset, execution base and zero flags. Store extents start at
0x208000 and 0x210000. Empty legacy tails and SIG1 remain supported.

[Screen loading](../../board/src/bin/player/media/screens.rs) currently
uses the SD playback transaction also used for preset writes. Defer on
internal playback, low reserve or an approaching boundary. Revoke before
writing, check admission between sectors and poll the service-aware bus
after each 256 bytes of destination CRC. Require storage retirement
before instruction synchronization and publication. Calls and audio
service callbacks are synchronous. No entry survives return. During
Music, OVL1 reports ID, length, CRC, cold ticks, ready and error.
Busy, storage/validation and retirement failures are codes 1, 2 and 3.
The resident UI remains reachable on failure in this first build.

Rust 1.96.0 on macOS arm64 produced ELF SHA-256
`4f23a0b22f58b34acb511fa8b2302385421c71af866b7e9a38794fe7f57bb1bf`
and standard 11 MiB candidate SHA-256
`51b87e259c442e3718b3c66c2b9cf7676fa484c4da148574f0e9ceb19c5e0a2e`.
The Settings and EQ images are 6,270 and 3,890 bytes.

| Free bytes | v1.2 baseline | First integrated link |
| --- | ---: | ---: |
| Low RX after 4,096 B reserve | 7,520 | 2,964 |
| Permanent extension | 4,204 | 2,504 |
| CAL per copy | 4,024 | 4,056 |
| Foreground | 864 | 832 |

The linked 5,066-frame music ring remains intact. No net resident gain
yet. Remove duplicate renderer bodies, qualify a stopped preload and
internal playback path, test corruption, reset and timing under load,
and prove the window physically before shipping. The optional loader
must never become a prerequisite for startup or recovery.

### Linked results

The three Virtual Nano endurance tests `playback_screen_replacement`,
`settings_and_home_keep_music_running_until_explicit_return` and
`peq_listener_flow_during_playback` passed on the ELF above. At 48 MHz,
the replacement test reported 2,468,305 ticks for Settings, unchanged
on wheel rotation, 1,951,442 ticks for EQ and 2,251,839 ticks for
Settings again. The corresponding load times were 51.42, 40.66 and
46.91 ms. MSP peaked at 112 B and PSP at 7,192 B. This covers a 48 kHz
SD WAV workload only. It does not measure high-rate refill latency or
physical output. `./scripts/slot-overlay.sh target/paired-slot.candidate`
passed on the standard slot. That independent proof exercises synthetic
records and SIG1. The linked endurance test exercises PLY1.

The v1.2 [main browser check](https://github.com/jgennari/OpenDAC/actions/runs/53306147645)
recorded 23 FLAC queue gaps and 23 output underruns. The browser
test now checks continuity first and reports crossing counts. All
timing and pitch limits are unchanged. Repeat on an unloaded host.

## Preloaded data and executable replacement (ea5b511)

The earlier timing results motivated staging data while stopped. After
the handoff proof the screen session (8) acquires SDMMC1 before playback,
checks the primary mapping, stages both images and retires the controller.
No executable entry is published at startup. The normal path does not
touch SDMMC1 to change screens. Settings and EQ share a single entry
at 0x03040021. Only one renderer can execute at a time.

| SYSRAM0 range | Use |
| --- | --- |
| 03040000–03044000 | Execution prefix, no retained state |
| 03044000–03046000 | Settings staging bytes |
| 03046000–03048000 | EQ staging bytes |

Each module must fit 8 KiB including the header. Slot extents retain
their 32 KiB spacing. The staged data has no callable addresses.
Each activation checks the destination CRC with audio service every
256 bytes. A failed activation revokes the old ID. A different intact
screen can still load. The resident error screen gives a way back.
When staging is unavailable the SD transaction can still read directly
under the earlier admission checks. Never reopen an active internal
controller. Revisit placement before increasing either bound.

On the pinned build, ELF SHA-256
`9bcc257341363c5f5c9f04d3f9fabb439988c7fbbd36c18dd9f30f5569ef693a`,
low RX had 6,084 B above reserve, extension 2,516 B free, CAL 4,056 B
per copy and foreground 832 B free. Both resident renderer bodies were
removed. The caller, snapshots, storage support and verification still
cost more than the displaced code. No additional free RAM is claimed.

```sh
export NANO_RX="$(./scripts/player.sh path)"
cargo test --offline --locked -p opendac-sim --lib -- --ignored --nocapture \
  linked_internal_playback_screen_replacement linked_music_preserves_sysram0_candidate \
  linked_music_usb_file_usb_dac_music_handoff linked_tools_overlay \
  linked_paired_image_formats_and_corruption
```

All five passed. With no removable card, the internal 48 kHz WAV
test saw zero SD reads, fresh matching sample pairs and DMA refills,
and 112 B MSP and 7,192 B PSP peaks. Settings, EQ and Settings again
took 691,768, 412,083 and 739,600 simulated ticks. Injecting an undefined
instruction into staged EQ produced error 2 with ready and identity
cleared. Back restored Settings and playback continued. This is
simulator evidence only. The 96 kHz canary test checks staged bytes
and untouched neighbors during ordinary playback without swaps.

## Current placement and recovery

The final EQ formatting work belongs to the module. Resident capture
copies bounded scalar fields and packs graph coordinates. The larger
EQ module and future edits need room beyond the initial 8 KiB limit.
Use these current half-open ranges in place of the first preload split.

| SYSRAM0 | KiB | Lifetime |
| --- | ---: | --- |
| 03040000–03043000 | 12 | One active executable, after validation |
| 03043000–03045800 | 10 | Settings source, never called |
| 03045800–03048000 | 10 | EQ source, never called |

Each linked image, including its 32-byte descriptor, must fit 10 KiB.
The extra 2 KiB in the execution prefix is alignment slack. Both
[the linker](../../board/playback-overlay/module.ld) and [the shared
validator](../../src/playback_store.rs) enforce the per-module limit.
Changing spacing requires coordinated changes to both consumers, the
staging code and the canary checks. The 32 KiB on-disk extents are
unchanged. Do not count the staging copies as additional code capacity.

The [data probe](../../board/src/library/highram/screens.rs) checks
quiescence and clock/reset state, exercises address lines in every page
and observes neighboring words and potential aliases. The resident
caller rechecks the companion before permitting any screen load. A
failed restoration enters Loader. Other probe failures leave screen
loading disabled with error 4. Failed native retirement also invalidates
the window. The probe tests memory behavior. Physical instruction
execution and rollback require independent evidence.

The first rebalanced link left 8,124 B above the main reserve, 5,096 B
free in the extension, 4,056 B in each decoder copy and 832 B foreground.
The changes from v1.2 are +604 B, +892 B, +32 B per copy and −32 B,
respectively. The proof page and 5,066 music frames remain intact.
This is a development measurement. The 32 KiB main growth target is
still short by 24,644 B. New modules must budget their own staging,
resident code and timing instead of assuming the entire gap is free.

## Playback acceptance on the rebalanced link

The standard slot from `38d4778` has SHA-256
`87d8dfb1c2d7cd7f53c1ccd369c8ecf27a2c47a1e3d349c759d4328cda42872d`.
The measured main, extension, decoder and foreground margins match
[the placement table and budgets](#current-placement-and-recovery).
The SD test changed wheel position during a 48 kHz WAV, checked the
rotated Settings pixels, left and reopened Settings, and checked the
pixels and reference PCM again. These tests run in the linked replay
group. To repeat the two workloads independently after building:

```sh
export NANO_RX="$(./scripts/player.sh path)"
cargo test --offline --locked --release -p opendac-sim \
  --test nano_endurance --test peq_matrix -- --ignored --nocapture \
  wheel_change_during_playback linked_peq_96khz_playback_screen_replacement
```

The active 96 kHz 24-bit FLAC test with EQ enabled compared every
I²S word across two consecutive tracks against a control run. All
688,130 words matched with one DMA start, zero reported underruns and
zero deadline misses. The MSP, PSP and CAL peaks were 112, 7,216 and
3,288 B. OVL1 reported Settings (6,270 B), EQ (8,080 B), then Settings
with the sealed checksums. Moving within Settings preserved the original
report. These are simulated results. A physical timing claim requires
separate measurements.

With only a firmware slot, Virtual Nano exposes SDMMC1 to the preload
and Signal Tools owners. Exposing it throughout Music made the library
discover a synthetic volume on both v1.2 and v1.3. The first Artists
open then took 21.72 million cycles. Restricting visibility restored
20.82 million cycles for both Artists and Albums, with no rereads on
reopen. Explicitly attached media remain available in every mode.
Use an attached card for tests of direct reads during playback.
