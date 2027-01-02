# Playback module placement audit

**Trial SYSRAM0 only in Virtual Nano.** Reserve no shipping bytes yet.
Use one optional window after validated split handoff, with exclusive
ownership through the last synchronous return. Invalidate on reset even
if SRAM survives. Keep startup, fallback and Loader return resident.
All ranges below are hexadecimal and half-open.

## What fits

Read-only check of the [17156f2 baseline](../verification/v120-nano.md)
with `shasum -a 256 "$NANO_RX"` and Python `struct` decoding ELF32
program headers (`<8I`). ELF SHA-256
`95cb1468f3a5c14933a3ef0fc73ee2d02b91a263ea7addc38ce45cd0f3a7ca20`.
Both RX loads clear the candidate. See [follow-up replay and simulator results](130-playback.md#placement-experiments-on-2027-01-02).

| SYSRAM range | Owner |
| --- | --- |
| 03024000–03030000 | Retained CAL source for worker restarts |
| 03030000–0303c000 | Permanent extension, first RX load |
| 0303c000–03040000 | 16 KiB lower witness area |
| 03040000–03048000 | Proposed 32 KiB window |
| 03048000–0304a000 | 8 KiB before known Loader body |
| 0304a000–0304e494 | Relocated sample, overlaps foreground at boot |
| 0304e000–03050000 | Foreground after handoff |
| 03050000–03088000 | Resident RX including proof, second load |

See [layout lines 42–61](../../src/nano_layout/mod.rs#L42) and
[linker lines 125–138](../../board/player.ld#L125). Require explicit
window bounds against companion growth and Loader relocation. Reject
window use for [legacy layouts](../../sim/src/nano/image.rs#L17).
Their catalog ends at 03044000 and retained CAL starts there.

## Evidence limits

[Saved Loader](../history/loader-compat.md#measured-handoff) starts replay
at 0304d34c with SP 03090000, processes three descriptors and branches
at 0304ab80 via module 0 data vectors. Preserve the empty third entry.
[Replay hooks](../../xtask/src/loader.rs#L212) substitute sector I/O,
cleanup and logging. [Memory::record_access](../../xtask/src/loader.rs#L99)
keeps only companion and player overlaps in the production trace.
The test build now checks the gap before that filter. The low-water check starts in
SYSRAM1. A [split replay pass](split-slot.md#exact-offline-loader-replay)
cannot exclude gap accesses, earlier boot activity or installed Loader
differences.

[CAP1 steps 2–3](cap-hardware.md#digital-bench-check) executed 03044000–03050000 after
handoff on one USB-powered Nano. Only the upper 16 KiB overlaps.
The lower half and concurrent playback remain unproved.

## Alternatives and next checks

- Keep SIG1 stopped-only because it borrows the music ring. Preserve
  SYSRAM1 above RX given the [030880d0 read and stack](../firmware/memory-map.md#executable-ranges).
- Second choice [HIGHRAM0 01010000–01020000](110-banks.md#physical-ledger).
  Check Core A Thumb fetch via indirect call or veneer beyond BL reach,
  CAL contention, reset, clocks and aliases. Preserve [catalog page
  witnesses](../../board/src/library/highram.rs#L11) and [CAL staging
  witnesses](../../board/src/decode_core/hardware.rs#L632). HIGHRAM1
  gaps flank live decoder code and require equivalent proof.
- Keep the gap check in offline replay. Preserve the
  [reserved word checks](../../sim/src/nano/session_tests.rs#L299)
  for legacy layouts. For the split player, narrow the exclusion to
  the exact live window once the renderer needs it. Keep guards active
  during swaps and check the contents against the expected module.
- Before physical execution require a reversible idle data probe with
  alias witnesses, clock/reset checks, stack margins and proven recovery.
  Stop on any mismatch. Follow the [playback gates](130-playback.md)
  for dual-core timing, cold boot and rollback before claiming ownership.
