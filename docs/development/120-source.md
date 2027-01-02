# Qualifying the running player's primary slot

At `959e7b2` the experimental board reader exists, but no player calls it.
Keep the standard two-module image unchanged for the first [dynamic executable
milestone](120-dynamic.md). Prove a stopped player can read its own bytes and
retire SDMMC1 before spending RAM on executable loading. Physical translation,
latency and safe SRAM ownership remain open.

## What reads what today

* The [saved Loader replay](../../xtask/src/loader.rs) substitutes sector
  copies from the candidate. `replay_split` checks the baseline read sequence
  with the mirror moved and the companion added, 192 extra sectors, exact
  companion writes, handoff and Reset points. [Player Reset](../../board/src/bin/player/device.rs)
  checks the 96 KiB already in RAM against a resident word checksum before
  entering the extension. Failure requests Loader. Neither operation reads
  the running player's primary through SDMMC1.
* [Internal](../../board/src/bin/player/media/internal.rs) translates local
  and USB filesystem LBAs through the selected partition start.
  [Emmc](../../board/src/emmc.rs) probes fixed MBR candidates 471040 and
  462848, requires a unique valid geometry with boot copies at +64 and +70,
  and confines normal I/O to the FAT partition. Keep these guards. The
  [stock bias evidence](110-storage.md) does not establish which slot booted.
* [PrimarySlot](../../board/src/emmc/app_slot.rs) builds under test or
  `--cfg opendac_experimental_app_slot`. It exclusively borrows active Emmc,
  requires partition 471104, checks reference magic and the last address
  against capacity, then compares all 512 header bytes. Each read checks
  range and issues one CMD17 through the polled FIFO. Transfer failure
  disables that reader. Dropping the borrow neither retires the controller
  nor prevents another borrow. The header is shared across same-layout builds.
* [Nano::load](../../sim/src/nano/mod.rs) decodes OpenDAC RX, CAL and
  extension into RAM. Only the retail branch installs an SDMMC1 image.
  Music mount feeds SDMMC0. `attach_emmc` replaces the controller and
  `take_emmc` removes it. Both [formatted images](../../sim/src/nano/emmc.rs)
  place the MBR at USER_START − 64 and leave sparse slot sectors zero.
  `retail` also seeds 64–65 and slot bytes at 8192 and enables special
  controller behavior. The [overlay test](../../sim/src/nano/slot_overlay.rs)
  runs a separate kernel against a modified prefix on that retail model.

## Proposed fixed self-check

Use one opt-in foreground command with no address, length or data arguments.
Build the expected header and descriptor sector from canonical constants
independently of the card. Check those constants against the final packed
image on the host. Pin the exact verified binary and independent double
Loader readback privately. Require byte equality before interpreting a bench
run. Compare the following ranges in order, counting the header already
consumed by `verify`. All intervals are half-open.

| Slot bytes | Relative sectors | Expected data |
| --- | ---: | --- |
| 0–0x200 | 0–1 | Full primary header |
| 0x200–0x400 | 1–2 | Table, both descriptors and unused zeros |
| 0x400–0x38400 | 2–450 | 224 KiB RX at 0x03050000 including vectors |
| 0x38400–0x50400 | 450–642 | 56 KiB CAL at 0x03024000 then 40 KiB extension at 0x03032000 |
| 0x50400–0x54000 | 642–672 | 30 zero sectors |
| 0x54000–0x54200 | 672–673 | Exact expected header again |
| 0x54200–0xb00000 | 673–22528 | 21855 zero sectors on this format |

Use one exclusively borrowed 512-byte scratch sector. Compare immutable
load ranges bytewise with their linked symbols, including the seal. Audit
any post-Reset modifications first. For changed ranges use pristine expected
bytes supplied by the build or fail qualification as incomplete. Never
compare scratch with itself. Stream a whole-slot digest to compare with the
host pin, without embedding a self-referential digest. Report only stage,
first failing relative sector, counts, geometry, mode, digest, elapsed times
and retirement. A header or companion checksum alone cannot establish identity.

For relative sector s require s < 22528, checked p = 8192 + s below capacity,
then argument p or checked 512 × p in byte mode. RX starts at 8194
(0x400400 byte argument), companion at 8642, mirror at 8864 and last sector
at 30719. Reject wrong layout before slot I/O. Never scan, retry at bias zero,
read recovery or source payloads from FAT. Identification metadata reads
are separate. Full success requires 22528 slot CMD17s and 2,883,584 FIFO words.
A shorter 673-sector prefix plus last-sector check is useful for iteration
but cannot certify the tail. For future subranges reject empty, overflowing
or out-of-slot byte intervals before issuing commands, then slice the first
and last sectors using the inclusive last byte.

### Ownership and retirement

1. Initially accept only idle [Control](../../board/src/bin/player/session.rs)
   with no mounted owner, native work, live audio, DMA, USB transfer or
   pending power transition. Quiesce [PEQ](../../board/src/bin/player/media/equalizer.rs)
   and recheck ownership since it can reopen parked Internal. Refuse busy
   requests without tearing down the library. [Slot::close](../../board/src/bin/player/media.rs)
   drops the volume and resets track state, so it is unsuitable as a
   transparent swap. Later support Music by borrowing the sole idle Internal
   owner or explicitly parking and restoring it with cache invalidation.
2. Acquire a dedicated foreground session before opening. Expose a checked
   normal open retaining `open_checked`'s error boolean. Current `open_mode`
   loses failed `abandon` via `.ok()`. With an SDMMC0 owner use
   `open_independent` as in [playback PEQ](../../board/src/bin/player/media/peq_store.rs),
   preserving shared reset. Reject overlap with discovery and remount.
3. Route every successful open through one cleanup path, even after header
   failure, timeout, cancellation or mismatch. End the borrow and require
   `release` to verify idle, clock stop and clean status. Never reuse a
   faulted session. A failed open with verified abandonment or a failed
   comparison with clean release returns a foreground error. Unverified
   abandonment or release overrides success, invalidates the destination
   and calls `session.release(false)`. Keep owners quarantined, block
   conflicting handoffs and require reset recovery. Publish only after
   verified retirement. Keep boot and Loader entry independent of this check.

### Evidence required before physical qualification

Add a non-retail fixture to Nano using immutable full validated primary bytes
separate from writable formatted media. Compose it at controller creation
and reattachment, strip it on eject, and replace it on firmware selection
or reboot from another image. Preserve absent-media tests and bare RX, ELF
and ODP1 behavior. Enable this path for full dynamic slots on desktop and
web. Ordinary CMD17 works below FAT. Reject any CMD24/25 overlap before
accepting data, including single writes currently possible there.

Trace guest command, argument, FIFO count and completion per sector in both
address modes. Assert zero writes and unchanged media. Mutate only backing
after RAM load, including same-header stale RX, companion, table, gap,
mirror and final byte. Inject absent/truncated media without sparse zero
fallback, wrong bias, ambiguous MBR, capacity failure, CRC, short FIFO,
timeout, cancel, stuck release and failed open cleanup. Assert first failure,
no further payload commands, retirement outcome, safe retry after clean
release and blocked reacquisition otherwise. Verify boot and recovery with
an unavailable store.

Only after simulator success and [bench](../deploy.md) and [recovery](../recovery.md)
checks, compare the same fixed run on supervised hardware with both Loader
preimages and unchanged post-run readbacks. Record installed commit and
command translation separately from simulator traces. Measure cold identify,
first read, warm runs of 8, 64 and 128 sectors within RX, comparison,
close and end-to-end time over repeated sessions. Report sample counts,
median, p95, maximum and failures separately. Check cancellation between
sectors and include in-flight timeout and cleanup in the eventual deadline.
No playback deadline or analog claim follows from host tests.

## Compatibility when adding payloads

* Preserve the 11 MiB envelope, both descriptors, original section length,
  mirror and [companion seal](../../src/player_image.rs). Propose a fixed
  resident format marker and expected directory bound to the build, plus
  a matching versioned directory at 0x54200. Pack sector-aligned records
  after it in ID order. Require exact count, IDs, ABI, build identity,
  offsets, stored and execution lengths, Thumb entry bounds and content
  digests against resident expectations. Reject overlap, overflow, unknown
  versions, missing records, extra data and nonzero padding. Read only
  resident-approved ranges. Integrity checks do not authenticate firmware.
* Keep unmarked historical slots on the exact zero-tail path. Never retry
  a malformed marked image as legacy. Share layout checks between
  [xtask](../../xtask/src/nano.rs) and [simulator](../../sim/src/nano/image.rs).
  Extend canonical reconstruction and whole-file comparison in both
  `verify_split_slot` (ELF plus independently built modules) and
  `verify_player_slot` (without ELF). The latter gates [packaging](../../xtask/src/package_player.rs)
  and [website staging](../../xtask/src/stage_release.rs). Replay both saved
  Loaders against the exact candidate with unchanged boot traces.
* Keep generic `candidate` support for historical single, diagnostic and
  split imports. Maintain stricter `validate_release_slot` label, full
  companion and seal checks. [app.js](../../sim/web/app.js) checks manifest,
  size and SHA-256 before [Wasm](../../sim/src/web_shell.rs) validates the
  release and the installer receives it. Local imports use the generic
  path only. Extend [browser smoke](../../scripts/nano-smoke.mjs) with
  malformed directory and payload cases even with matching manifest hashes.
  Require rejection before installer enablement and retain local fallback.
* [WebUSB](../../sim/web/slots.js) trusts its caller for canonical validation.
  Keep known stock secondary, double snapshots, original pair backup,
  primary-only header-last writes and both final comparisons. An older
  installed release is unknown to a new site's exact-byte classifier.
  Restore stock through its matching verified installer or documented
  recovery first. Do not relax interrupted-chunk matching. Compare staged,
  ZIP, standalone and live bytes including the tail.

## Host evidence at 959e7b2

Cargo tests used `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`.

* `cargo test --offline -p opendac-board --lib emmc::` passed 16 tests,
  including all four app-slot tests. One private disk inspection was ignored.
* `cargo test --offline -p opendac-xtask --lib split_slot_uses_canonical_descriptors_and_rejects_mutations`
  passed one test.
* `node --test scripts/tests/slots.test.mjs` passed six mock transaction tests.

No linked player run, private replay, hardware access or timing measurement
was performed. The proposed qualification and format changes remain unimplemented.
