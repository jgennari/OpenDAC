# Developing for the v1.1.0 memory architecture

Start with the [current memory map](../firmware/memory-map.md), then measure
the linked build. The [bank audit](110-banks.md) and [storage study](110-storage.md)
describe the **v1.0.1 starting point**. Stage 1 of the bank audit moves the
internal boundary of the same 96 KiB companion. Later stages are proposals.
The [simulator experiment](../../experiments/slot-overlay/README.md) runs
separately. The v1.1.0 player boots two modules once and keeps its
code resident. [Signal Tools](120-dynamic.md) borrows the inactive music
ring. [Playback screens](130-playback.md#current-placement-and-recovery)
use a separate, probed SYSRAM0 window while music runs. See the
[Nano results](../verification/v130-nano.md) for measured limits.

## Decide where a change belongs

| Requirement | Placement | Check |
| --- | --- | --- |
| Must work before validation or when the companion is missing | Main RX | Inspect vectors, Reset, checksum, fault and Loader paths, including constants and all callees |
| Interrupt, DMA, clocks, storage ownership, USB transport, recovery or deadline service | Permanently resident | No swappable callees, literals, callbacks or jump tables. Include preemption in stack tests |
| Foreground after successful validation, including display, library mount and preset handling | Main RX or permanent extension | Match a bounded group in [player.ld](../../board/player.ld), inspect actual ELF placement after optimization |
| FLAC, MP3 or live worker DSP | Core B | Charge the retained image and its execution copy. Check CAL stack, workspace and refill deadlines separately |
| New foreground state or buffer | A named arena with an owner | Show lifetimes from boot to reset and all concurrent users. Stack, catalog, crash record and alignment are separate costs |
| Settings or Equalizer drawing | Corresponding PLY1 renderer | Check the 10 KiB limit including descriptor, snapshot size, pixel parity and audio service gaps. State and input remain resident |
| Optional operation available only while stopped, with a resident fallback | Candidate for a future executable overlay | Prototype independently and prove positive net savings before changing the player |

A linker section is a placement decision. A runtime overlay needs a way to
restore evicted bytes and exclusive ownership through the last return.
Drawing another screen while audio plays cannot evict the decoder, EQ processing,
input service or playback state. Keep gapless transitions independent of a
fresh flash read. Do not repurpose the CAL source after first launch. The
worker may be relaunched and restored from that copy.

## Measure before and after

From a clean checkout, use the same host, features and compiler for both
links. Save the first report outside the build tree. Use a different name
for the second report. These examples assume Rust 1.96, llvm-tools-preview,
thumbv7m-none-eabi and the [player prerequisites](../firmware/hardware-player-build.md).

```sh
./scripts/with-mp3-toolchain.sh ./scripts/player.sh build
elf="$(./scripts/player.sh path)"
cargo run --offline --locked -p opendac-xtask -- verify-memory "$elf"
./scripts/player-metrics.sh "$elf" target/current.tsv target/current.json
./scripts/player.sh check
```

The report compares to [v1.0.1](../verification/metrics.md). For branch costs
subtract your two reports, including alignment and veneers. Large inlined
functions and anonymous constants can land in the unattributed row. Check
the linked symbol addresses with Rust llvm-nm and disassembly with
llvm-objdump. Recheck placement when compiler versions or Rust symbol
names change. Before a distribution handoff run the host suite and
`./scripts/with-mp3-toolchain.sh ./scripts/build-dist.sh --verify`.
Check the manifest commit, dirty flag, image hashes and skipped checks.
Run `./scripts/slot-overlay.sh` after building the distribution to repeat
the independent SDMMC1 proof. Never install its test data.

### Reading a budget

* Low RX policy free equals the gap below the proof page minus 4,096 bytes.
  The proof page itself is a separate 4,096 bytes. Leave both intact.
* Extension free equals the extension end minus its used end. The Loader
  populates the whole slot including padding. Free bytes in the two regions
  cannot satisfy one indivisible function unless a new link moves code.
* The smaller of the source and execution limits constrains CAL. A larger
  execution gap does not allow more retained code. Never add the two margins.
* Static memory checks do not measure peak stacks. The standard replay
  exercises a particular pause and restart path. Add tests for your own
  heaviest call chain, including interrupts, error handling and retirement.
* Report failures or a forecast that a specific feature will exceed its
  applicable budget. For a passing fit, record the deltas in the change
  evidence. Avoid treating reserve proximity as a device-wide emergency.

For example, a 5 KiB function needs 5,120 contiguous bytes plus any new
constants, alignment and call stubs. A 4 KiB free extension cannot hold it
even if another 3 KiB remains in low RX. Move a separable group or choose
another placement and relink. A smaller feature can still fail if it grows
the foreground arena or exceeds the PSP margin.

### Evidence for each change

Record the base and candidate commits, host/toolchain, build role and ELF
hashes. Fill this table in the issue or a linked verification note.

| Measurement | Before | After | Limiting case or artifact |
| --- | --- | --- | --- |
| Low RX used / physical free / policy free | | | |
| Extension used / free | | | |
| CAL retained / execution span / limiting free | | | |
| Foreground, scratch, catalog and other changed owners | | | |
| MSP, PSP and CAL peaks and workload | | | |
| Transition latency, minimum audio reserve and underruns | | | |
| Simulator, digital Nano and measured analog results | | | |

## Extending playback screens

The paired images on the verified v1.3 build occupy 6,270 B for Settings
and 8,080 B for Equalizer. That leaves 3,970 B and 2,160 B respectively
inside the two separate image limits. Alignment and code generation can
change those costs. Check the linked binaries after every edit. Both
source slots are occupied. Adding a third screen requires a storage and
staging decision even if its code would fit the execution window.

Keep module inputs synchronous and self-contained. Never retain UI
references or call a renderer from the audio service callback. Re-run
[the linked screen tests](130-playback.md#playback-acceptance-on-the-rebalanced-link)
alongside corrupted-cache rejection, internal playback and USB handoff.
Inspect low RX and extension costs even for renderer-only changes.
A new snapshot field can change the resident caller and its stack use.

## Proving a future overlay

1. List simultaneous modes and transitions. Start with a cold foreground
   operation that can fail without losing playback or recovery. Pick two
   mutually exclusive groups and count the actual displaced bytes. Include
   the resident manager, metadata, staging, alignment, calls and largest
   active module. Compare whole-system peaks before claiming savings.
2. Link each module at the identical run address with a versioned, narrow C
   ABI. The [proof linker](../../experiments/overlay/overlay.ld) enforces
   entry, size and lack of writable globals. Keep persistent state resident.
   Inspect all references and fail the build on unresolved imports. Never
   keep a raw entry, borrowed data, vtable or queued callback after return.
3. Prove the window on hardware before allocating it. The test interval
   overlaps recorded stock state. Keep the 32 KiB Loader margin, explicit
   reservations, unqualified gaps and PMUSRAM out of the allocation
   budget. The v1.3 window is dedicated to the two playback screens.
4. Prove physical mapping with known bytes from an unchanged standard slot.
   Measure cold and warm reads, errors and release separately. Use an
   exclusive owner. Stop scheduling requests, retire callbacks and DMA,
   invalidate the old module, load bounded sectors, verify identity, ABI,
   size and destination bytes, synchronize instructions, then publish.
   Quarantine failed retirement. Return to a resident path on rejection.
5. Define one versioned package contract across slot generation, padding
   checks, Loader replay, desktop, web, restore and update. The proof's
   synthetic record offsets are not a released format. Keep the trusted
   catalog bound to the exact firmware build. CRC alone only detects damage.
6. Exercise truncation, wrong IDs, stale records, failed sectors, lost power,
   bad copies, cancellation, repeated swaps and callbacks at boundaries.
   Compare direct and swapped results. Exercise browsing during 96 kHz wet
   playback, gapless transitions, USB retirement and return, warm and cold
   boot and Loader recovery. Record hardware results independently.

Follow [deployment](../deploy.md), [recovery](../recovery.md) and
[supervised player qualification](../verification/player-qualification.md).
[Issue #9](https://github.com/jgennari/OpenDAC/issues/9) tracks physical RAM
ownership and recovery. [Issue #10](https://github.com/jgennari/OpenDAC/issues/10)
tracks digital deadlines. Leave missing measurements open.
