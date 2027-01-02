# Signal Tools execution window

For the [dynamic player](120-dynamic.md), try **0x03018000..0x03020000**
first for both independently linked renderers. This gives 32,768 B including
constants and alignment, with no new bank and no reduction to music buffering.
It requires a Tools-specific arena view and renderer constructor. **Today no
window is leased for execution.** A stopped-only helper could borrow retired
USB space, but its code would disappear before the first generated block.

## Production measurement

At `959e7b2` on macOS arm64, Rust 1.96.0, LLVM 22.1.2, standard split
Thumb player, the offline layout check passed. Player ELF SHA-256 was
`eb594c609686333021afebeecff25a4c96b22794d87d61f81d323618d78a1dbc`.
Reproduce from the repository root with the pinned toolchain available.

```sh
export RUSTUP_TOOLCHAIN=1.96.0 CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
./scripts/with-mp3-toolchain.sh ./scripts/player.sh build
elf=$(./scripts/player.sh path)
bin=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | awk '/^host:/ {print $2}')/bin
"$bin/llvm-nm" "$elf" | grep -E '__native|__cal_rx|__usb|__flac|install_source'
"$bin/llvm-objdump" -d "$elf" | grep -A52 'install_source.*>:$'
cargo test --offline --locked -p opendac --lib signal::live
```

All four host Live tests passed. The linked `install_source` at 0x0306dde0
adds 0xf400 to 0x03010000 and copies 0x80 bytes. A separate diagnostic
build with `RUSTC_BOOTSTRAP=1 RUSTFLAGS=-Zprint-type-sizes` printed the Thumb
field sizes below before failing to link with overlapping RX sections.
Only the normal build supplies the linked bounds and hash. These are static
and host results. No overlay execution, simulator timing or Nano measurements.

All ranges are half-open. The [linker](../../board/player.ld) names 37 KiB
frame and 32 KiB ring partitions, but [native.rs](../../board/src/bin/player/native.rs)
lays one Arena across both. Its reserve crosses `__flac_ring` at 0x03019400.

| SYSRAM0 | Bytes | Owner during Tools |
| --- | ---: | --- |
| 03010000..03016a80 | 27,264 | Linked rolling storage, including banks, silence, descriptors, IRQ state and guards. Direct buffers (7,680 B) alias offset zero |
| 03016a80..03017980 | 3,840 | Staging, 480 stereo pairs of 32-bit words |
| 03017980..03017d40 | 960 | Timer 12, zero-sized MMIO, alignment 4 and PEQ 944. Total Scratch 32,064 |
| 03017d40..0301f3fc | 30,396 | Exclusive Ring borrow, 5,066 packed stereo frames |
| 0301f3fc..0301f400 | 4 | Align Live to 8 inside the 8,192 B source array |
| 0301f400..0301f480 | 128 | Live generator, selection, remaining frames and gain. Player retains its mutable reference and desired signal |
| 0301f480..030213fc | 8,060 | Unused input suffix after initialization |
| 030213fc..03021400 | 4 | End padding of the 70,656 B Arena |
| 03021400..03021c00 | 2,048 | FAT reservation, inactive for Tools. Music clears cache keys on start |

[USB modes](../../board/src/bin/player/usb/modes.rs) overlay
03010000..03018000 with two 16 KiB File banks or Audio (1,116 B).
After verified retirement that same 32 KiB is **32,064 B Scratch plus
704 B reserve**. The [IRQ](../../board/src/bin/player/native/irq.rs)
derives its storage pointer from the arena base. USB retirement contributes
zero extra bytes during rendering. USB Control can still run. The diagnostic
DMA alias in boot scratch supplies no additional memory either.

## Choices and blockers

* **Split the music and Tools views.** [Render::service_tool](../../board/src/bin/player/native/render.rs)
  feeds staged samples directly to `refill_live`. Linked silence and abort
  also bypass PCM storage. But `new_linked` always constructs a
  [Ring](../../board/src/bin/player/native/ring.rs) holding
  `&'static mut Reserve`. An empty ring still owns every byte. Give Tools no
  ring, exclude music methods including reserve telemetry, and retain the
  shared Scratch, IRQ, PEQ retirement and output paths. Keeping Live in
  place leaves only 30,400 B contiguous between Scratch and Live, or
  29,696 B from 03018000. Move Live to fit 32 KiB. The 38,592 B after
  Scratch through FAT start then fit 704 B guard, 32 KiB RX, relocated Live
  at 03020000..03020080 and 4,992 B spare through 03021400. Leave FAT alone.
  A 512 B transfer buffer could fit at 03020200..03020400 if required.
  Keep music's complete Arena and gapless chain unchanged.
* **Smallest change for a small pair.** With Live unmoved, 0301f480..030213fc
  gives 8,060 B, or 8,032 rounded down to whole 32 B units. Explicitly
  redefining padding and leasing FAT extends this to 10,112 B through
  03021c00. Only one aligned 4 KiB page fits. Use
  03020000..03021000 for a single page. Never extend into the separation
  above FAT. The [experimental page](../../experiments/overlay/src/abi.rs)
  at 03022000..03023000 contains [stock data](../../src/nano_layout/mod.rs)
  at 03022fc8.
* **Reuse CAL execution RAM if avoiding the renderer split.** Link at
  01028000..01030000 for 32 KiB, inside the measured 45,128 B mirror
  ending 01033048. The full 48 KiB budget ends 01034000 and would require
  qualifying the extra 4,024 B too. Tools skips both `prepare_local_rx`
  and worker launch. Hold CAL in verified reset throughout. Preserve
  HIGHRAM0 worker state (01000000..0100dc00), the immutable source
  03024000..0302f048 and its reservation through 03030000, and permanent
  extension through 0303c000. Revoke any PreparedRx before reuse.
  [prepare_local_rx](../../board/src/decode_core/hardware.rs) samples twice,
  probes the final words, compares against source, recopies on mismatch
  and verifies before a new local session, including WAV. Require this
  before releasing CAL again. Never swap between chained tracks. Budget
  the extra restore time. CAL fetch and Core A data access do not prove
  Core A instruction fetch at either clock.
* **Dedicated comparison.** 01034000..0103f000 is 44 KiB beyond maximum
  CAL, within the linker's 92 KiB CAL_RX region. A 32 KiB reservation at
  01035000..0103d000 would leave page separation at both ends. Partition
  the linker and verifier first. [Catalog proof](../../board/src/library/highram.rs)
  uses these pages as read-only witnesses. It qualifies writes only to the
  catalog at 0103f000..0105f000. This option consumes new capacity. Do not
  combine disjoint gaps, count the CAL source twice or borrow Loader RAM.

## Admission and retirement checks

1. Start invalid on Reset, even with retained bytes. Keep boot, companion
   checks, fault handling and ROM return resident. Follow
   [native_tool_start](../../board/src/bin/player/media/playback.rs) through
   PEQ quiescence, verified music unmount/card shutdown, exclusive
   [LiveTools acquisition](../../board/src/bin/player/session.rs) and
   completed FlacArena proof. It writes, checks and clears all 72,704 B
   in 512-word slices. An incomplete poll releases ownership for retry.
   USB restarts incomplete probes. Never load before success.
2. Check idle audio, DMA, storage, handoff and CAL reset before access.
   For HIGHRAM also reject `handoff.resets[1] & 2 != 0` as the worker does.
   Perform bounded read, checked storage close and destination verification
   before APLL changes. Currently `arm` calls Live::new early, then changes
   RAM timing and clocks and clears **all** Arena bytes with
   `arena.write_bytes(0, 1)`. Replace this clear for SYSRAM Tools with
   field initialization excluding RX. Never create a mutable whole Arena
   or input reference spanning executable bytes. Synchronize with DSB/ISB
   before entry and recheck guards after clock changes.
3. Export and check the selected bounds in Rust, linker and ELF verifier.
   For the proposed split assert `CODEC_BASE + size_of::<Scratch>() <= rx_start`,
   `__usb_work + USB_BYTES == rx_start`, `rx_end == rx_start + 32768`,
   `rx_end % align_of::<Live>() == 0` and
   `rx_end + size_of::<Live>() <= __flac_fat`. Keep buffer offset zero,
   music reserve ≥ 4,800 frames and Arena within FAT_OFFSET. For CAL reuse
   require `__cal_rx_base == rx_start && rx_end <= __cal_rx_end` for the
   measured-copy option. Reject overflow, mutable segments, out-of-range
   literals and entries. Validate even entry offsets inside verified text
   before setting Thumb bit 0. Keep resident RX reserve and proof page.
4. Pin until all foreground calls return, including codec volume service,
   capture callbacks, pause, fade and drain. Panel sleep is no release.
   Keep IRQ code, descriptors and callbacks resident. Require checked IRQ
   disarm (NVIC enable and pending clear, transfer and error masks
   read back disabled), DMA abort, output release, renderer retirement, cleared tool
   and source references, then `storage_idle` worker, route, clock and RAM
   restoration. STORAGE and QUARANTINE are busy. Revoke dispatch before
   handing back Control, remounting, switching USB or granting
   [Quiescent](../../board/src/bin/player/device/session.rs) for shutdown
   or Loader. On bad bytes with verified cleanup return a foreground error.
   On uncertain retirement block the session and prohibit reuse.
5. Before admission test A/B/A with canaries and reversible page/alias
   witnesses across SYSRAM, both high banks, companion and catalog.
   Check actual Core A fetch at idle and playback timing, IRQ preemption,
   stack peaks, failed close, interrupted proof, stale warm reset, Tools
   to USB and Tools to WAV/compressed restore. Require separate simulator
   and supervised physical evidence. No net code saving is established here.
