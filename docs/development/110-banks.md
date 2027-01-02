# v1.1.0 Nano SRAM and executable banks

Design review against `fa3fb5e`, standard split IRQ player. **Keep a permanently
reachable recovery and audio kernel in SYSRAM1. First rebalance the existing
companion. Qualify a larger in-place extension before introducing any runtime
code swapping.** The decoder source remains live even between tracks. Releasing
it would buy writable space but would bring no additional instructions into
RAM by itself.

## Physical ledger

Hex addresses omit the leading `0x`. Ends are exclusive. Sizes are KiB
(1,024 B). Each row counts physical memory once, including inaccessible or
unqualified space. Sources are the [bank definitions](../../board/src/lib.rs),
[layout](../../src/nano_layout/mod.rs), [player linker](../../board/player.ld),
[worker](../../board/src/decode_core/hardware.rs) and
[runtime arena proof](../../board/src/library/highram.rs).

| Bank and interval | KiB | Ownership and last use |
| --- | ---: | --- |
| SYSRAM0 03000000–03003000 | 12 | Below MSP. Unknown boot use, exclude. |
| 03003000–03004000 | 4 | Reset MSP then exceptions, guard and watermark through faults. |
| 03004000–03008000 | 16 | Startup pattern and clear, then card and media through reset. Last 4 KiB includes 4,064 B listing space and 32 B CAL marker at 03007fe0. Mount invalidation releases keys only. The linker PCM alias at the base gives no second pool. |
| 03008000–0300a000 | 8 | Thread PSP including foreground calls and exception frames. |
| 0300a000–0300b000 | 4 | Retained crash record, session breadcrumb and emergency stack across warm handoff. |
| 0300b000–03010000 | 20 | Explicit reservation, possible stock state. Simulator sentinels cannot establish ownership. |
| 03010000–03021400 | 69 | Native DMA, descriptors, staging, PCM and input across 37 + 32 KiB, including Tools. USB File (two 16 KiB banks) or DAC gets the first 32 KiB exclusively after retirement. |
| 03021400–03021c00 | 2 | FAT cache, keys initialized for track use. Full 71 KiB participates in arena proof. |
| 03021c00–03024000 | 9 | 1 KiB page tail then two pages of separation including stock data landmark 03022fc8. Keep clear. |
| 03024000–03032000 | 56 | Loader delivers CAL plus zero fill. Immutable during the boot. |
| 03032000–0303c000 | 40 | Validated Core A extension, live through playback and mode changes. |
| 0303c000–0304e000 | 72 | Unassigned to player. Lower 56 KiB precedes known relocated Loader, upper 16 KiB intersects it. No implied delivery rights. |
| 0304e000–03050000 | 8 | Loader then in-place DeviceMenu after handoff until reset. Budget only linked unused tail, 32 B alignment. |
| SYSRAM1 03050000–03087000 | 220 | Resident RX from Loader through recovery, including 1 KiB vectors, 4 B companion checksum, constants, exidx, alignment and 4 KiB minimum free. |
| 03087000–03088000 | 4 | Fixed high-page startup proof. Preserve even after execution. |
| 03088000–03090000 | 32 | Loader margin. Observed read at 030880d0 and initial Loader SP at 03090000. |
| HIGHRAM0 01000000–01001000 | 4 | CAL reset alias, vectors and fault latch. |
| 01001000–01003000 | 8 | Guarded CAL stack through retired watermark read. |
| 01003000–01004000 | 4 | Shared mailbox and context through confirmed reset. |
| 01004000–0100d400 | 37 | FLAC or MP3 workspace reinitialized under reset. |
| 0100d400–0100dc00 | 2 | PEQ DSP state, control and guard through retirement. |
| 0100dc00–01020000 | 73 | Unassigned. First 9 KiB shares a 32 KiB block with worker state. Last 64 KiB is a possible worker expansion after qualification. |
| HIGHRAM1 01020000–01028000 | 32 | Below CAL, unassigned. Preserve boundary witnesses. |
| 01028000–01036000 | 56 | Maximum CAL execution copy. Only actual linked length staged. |
| 01036000–0103f000 | 36 | Separation at maximum CAL size. Possible growth subject to source capacity and alias probes. |
| 0103f000–0105f000 | 128 | After idle proof, 122,112 B catalog and 8,960 B PEQ library and FAT. Both survive USB and remount even when entries expire. |
| 0105f000–01060000 | 4 | Upper guard and proof witnesses. |
| PMUSRAM 03090000–030a0000 | 64 | Separate power domain, no player ownership or execution proof. Exclude. |

Totals are 320 + 256 + 128 + 256 + 64 = 1,024 KiB. The 32 + 36 KiB
HIGHRAM1 gaps are disjoint. The 92 KiB linker span from CAL base to catalog
is a destination ceiling only. The historical unified mirror and
`CAL_RX_END` arithmetic would overlap today's catalog. Use split symbols.

[Media](../../board/src/bin/player/media.rs) rechecks the whole companion
after the reversible catalog probe. A refused proof can leave scanning and
Control available without PEQ storage. Suspected aliasing blocks local use,
failed restoration takes the resident rejection path. Drop high RAM references
on quarantine. Repeat proofs and initialize owners on every boot, including
warm resets. See [high RAM ownership](073-highram.md).

[Session handoff](../../board/src/bin/player/session.rs) must finish mute,
drain or abort, IRQ disarm, DMA and output release, SD and CAL retirement
before granting overlapping storage. Cancel partial arena probes, quiesce PEQ,
withdraw File LUNs or stop DAC and disconnect before reuse. Failed teardown
keeps the old owner and blocks switching, standby and normal Loader return.
Pause, EOF notification and an idle menu are insufficient release signals.
The [earlier lifetime tests](057-lifetimes.md) predate the expanded USB and DSP
reservations.

## What can execute

The [slot](split-slot.md) is 11 MiB. Only 320 KiB arrives as payload.
Module 0 copies slot 000400–038400 to 03050000. Its zero-length data
destination supplies VTOR and the initial SP and Reset pointer. Module 1
copies 038400–050400 to 03024000. Preserve zero unused descriptors including
the third entry, section length, 16 KiB aligned header mirror at 054000 and
canonical padding. The [saved Loader](../history/loader-compat.md) processes
three entries and relocates to 0304a000–0304e494. Neither spare slot bytes
nor a spare descriptor establishes an executable mapping or runtime reader.

* [Reset](../../board/src/bin/player/device.rs) checks all 24,576 companion
  words including padding against 03050400 before entering extension code.
  Keep barriers and resident Loader rejection independent of either module's
  optional services. The checksum detects damage and provides no authentication.
* [CAL link](../../board/cal.ld) emits RX at its execution address.
  [Binding](../../xtask/src/split.rs) attaches nonallocated `.cal_module`,
  ABI 2, matching context and codec sizes and alignments, and four odd
  in-range offsets for worker, reset, fault and park.
  [Source aliases](../../board/split-player.ld) are translated to final PCs.
  Never branch into the retained bytes as Core A code. Keep both links free
  of mutable statics and reject orphan allocated sections or unexpected loads.
* The Core A ELF has two RX loads. First-match text selectors already move
  display, mount, preferences and PEQ work. LTO can move callees and leave
  constants resident. Audit final symbols, indirect targets, literal pools,
  tables, veneers and panic paths. SYSRAM banks are within Thumb BL reach.
  High RAM is roughly 32 MiB away, beyond ±16 MiB, requiring explicit
  indirect calls or veneers. Core B fetch there and Core A data reads do
  not establish Core A instruction fetch, latency or availability during
  clock changes. Keep high RAM optional and outside recovery.
* The [CAP1 trial](cap-hardware.md) executed a copied fixed function in
  03044000–03050000 on one USB-powered Nano. Only 40 KiB of that interval
  now avoids DeviceMenu. It overlaps Loader at delivery. A post-handoff
  copy consumes an equal source unless compressed or subsequently reused.
  No fetch evidence there covers the lower 0303c000 gap.

## Retained CAL decision

[Native start](../../board/src/bin/player/native.rs) prepares RX for every
local plan including WAV, excluding Tools. At settled idle with CAL reset,
`prepare_local_rx` compares destination with source, repeats the destination
activity scan, probes and restores the last two words with adjacent, source
and HIGHRAM0 witnesses, then copies and compares on mismatch. Release under
the playback profile follows vector readback. A matching warm image still
reads the source. For C actual bytes the bulk traffic is 3C on a hit and
7C on a miss including C written, excluding fixed probes and barriers.
At 56 KiB this is 168 or 392 KiB per preparation.

1. **Retain and trim padding first.** Repartition at build time. Runtime
   writes into padding would break the second checksum and witness assumptions.
2. **Relocate the source only for a demonstrated data need.** A 48 KiB
   source cannot fit the 40 KiB CAP1 remainder. A qualified 64 KiB HIGHRAM0
   tail could hold it at the cost of 48 KiB there, 144 KiB minimum traffic
   for read, write and readback, new alias checks and a common power failure
   domain with CAL. This trades banks, yielding zero net SRAM.
3. **Single-copy experiment only.** Stage once after companion recheck and
   before publishing a new owner. Replace source-based entry arithmetic,
   comparisons and witnesses with resident offsets, expected digest, guarded
   readback before each launch and verified retention across every clock,
   standby and USB transition. Invalidate on reset or power change. On loss
   refuse playback and require a fresh Loader reload. Never run stale bytes.
   This could release 56 KiB today or 48 KiB after trimming, forfeiting
   automatic repair. A digest cannot reconstruct CAL. Reject this for the
   first stage. Executing CAL directly in SYSRAM0 instead would release the
   destination only and requires a new CAL link, fetch and contention proof.

## Staged implementation and cost gates

Use the [paired recipe](player-recipe.md) and [memory checker](../../xtask/src/memory.rs)
on both pinned toolchains. Record ELF hashes, low free minus 4,096 B,
extension used end, CAL length, foreground use and all stack peaks before
and after each change. No current ELF was measured for this audit.
[Historical PEQ links](../verification/v073-peq.md) illustrate sensitivity.
One had 4,300 B low free (204 usable), 37,140 B extension and 45,160 B CAL.
A later link had just 28 B above reserve. Do not combine those snapshots.

| Stage | Physical proposal | Increment over current |
| --- | --- | --- |
| 0 | Pin vectors, Reset, checks, fault and crash, Loader, clocks, watchdog if used, IRQ, USB transport, DMA, audio deadlines, retirement and dispatch in resident RX. Keep display and browsing callable during music. | 0 B gained. Move cold leaf groups out until kernel plus new gates fits with reserve. |
| 1 | 48 KiB CAL at 03024000, 48 KiB permanent extension at 03030000, same end. | +8,192 B Core A, −8,192 B CAL capacity, zero additional sectors or copy. Example above leaves 3,992 B CAL and 12,012 B extension. |
| 2 | If needed and qualified, extend module 1 to 128 KiB through 03044000. Keep 48 KiB CAL and 80 KiB permanent extension. | +40,960 B Core A cumulative, 64 extra sectors, 8,192 extra checksum words per pass, payload end 058400, mirror 05c000. Leaves 24 KiB before known Loader body. |
| 3 | Only if delivery becomes limiting, trial two mutually exclusive 32 KiB foreground banks for File and DAC policy in one 03044000–0304c000 run window after handoff. Keep transport, teardown and common UI permanently reachable. | 64 KiB raw sources for 32 KiB live. With a 32 KiB source budget carved from stage 2, both packed banks plus metadata must fit at ≤50% combined size. Otherwise keep stage 2. |

Stage 1 requires moving the boundary in layout, linker assertions, high RAM
bounds, packer, verifier, simulator and tests together. If CAL exceeds 49,152 B
on either host, retain 56/40 or qualify stage 2 with 56/72. Stage 2 needs new
Loader traces and physical delivery proof before use. Preserve the 32 KiB
SYSRAM1 margin in every case.

Stage 3 overlaps the departed Loader and requires a separate overwrite and
return trial. Link each bank for the same final VMA with distinct packed
sources. Use a resident bounded decoder, fixed versioned entry table and
generation-checked handles. No exported references into bank storage. Switch
only from resident code with no outstanding returns, callbacks, IRQ readers,
DMA or borrowed state. Unpublish, drain, bounds-check, unpack, verify full
output, synchronize instruction visibility, then publish. On failure remain
in resident Control. Never unpack on an audio deadline or depend on SD while
File owns it. Each full switch moves at least packed length + 64 KiB for
input, output and readback. At 16 KiB input and an illustrative 20 MiB/s
aggregate this alone takes 3.91 ms. Measure decode and bus stalls separately.
Net savings equal raw minus packed bytes less decoder, tables, gates, veneers
and alignment. Charge scratch and stack separately. Require positive measured
savings and no timing regressions before proceeding.

## Verification before promotion

1. Run paired layout, size and panic audits and canonical slot comparison.
   Reject one-word overruns, bad offsets, ABI drift, unexpected cross-bank
   references and corrupt CAL, padding, extension or overlay. Replay the exact
   candidate against both private fixtures with `./scripts/player.sh bench-check`.
   Compare every sector, relocated Loader accesses, VTOR, SP, PC and first
   extension fetch. The [two fixtures](cap-loader.md) share one implementation
   and stub storage and cleanup.
2. In Virtual Nano seed stale banks and guards. Inject alias, gating, reset,
   torn copy, failed restoration, pending IRQ and stuck DMA. Verify refusal
   before fetch, quarantine and warm crash preservation. Compare PCM and
   PEQ bypass against baseline, mixed gapless restarts, USB round trips,
   card removal, standby and Loader. Require intact guards, measured MSP
   and PSP with ≥256 B free each, CAL stack margin recorded, zero underruns
   and missed deadlines. Compare worst switch and start times and minimum
   ready audio on identical fixtures.
3. For a later authorized bench run use a clean `./scripts/build-dist.sh --verify`
   manifest with private checks accounted for, [deployment](../deploy.md)
   and [recovery](../recovery.md). Verify both backups, secondary unchanged
   and primary readback. Start with fixed indexed data and resident checks
   before any new fetch. Verify each boundary and neighboring witnesses,
   then a fixed Thumb function with known results per block. Repeat after
   idle, boosted playback, USB and wake. Never probe live Loader or DMA.
4. On one healthy HW 1.0.0 Nano with jack empty and other HID clients closed,
   record firmware separately and follow [player diagnostics](../verification/player-qualification.md).
   Announce sampling for `./scripts/qualify.sh --device nano --suite player --seconds 60`.
   Have the operator play then stop before the end and leave idle for stacks.
   Repeat for MP3, FLAC, WAV, highest supported wet PEQ rate with browsing,
   File and DAC transitions. Record frame counts, faults, PRF1 if available,
   CAT1, stack peaks, boot and switch times privately. Missing counters are
   unavailable. Check USB boot, battery cold start, warm restart, shutdown,
   Loader return and rollback with full readbacks. Require demonstrated
   independent recovery before deliberate early-failure trials. Stop on
   mismatch, guard damage, timing loss or recovery failure.

The [prior split run](../verification/split-nano.md) reached both codec frame
counts but failed overall health. Neither that run nor simulator playback
qualifies these proposed addresses. Analog output requires separate equipment
and measurement. This audit performed no hardware tests.
