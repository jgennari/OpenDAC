# v0.6.0 USB File stall investigation

## Bench history and source comparison

The HW 1.0.0 Nano and macOS completed three 480 Mb/s sessions on `2976d76` with both volumes mounted, checksum-verified remounts and normal ejects. That build used up to eight sectors per removable SD call and one sector per internal call. `aeb4e4a` raised the removable cap to 32, made up to eight-sector internal reads and writes available, and selected 24 MHz on eligible internal SD. The range also changed the idle arena and packed MP3 tables. Both volumes mounted on `aeb4e4a`, then disk identification stopped progressing, macOS reported errors on both LUNs, and USB repeatedly re-enumerated. This happened before benchmark file creation, after the host had already written 27,648 internal bytes. The ten-second restart left no warm crash record or device counters. Restoring the exact `2976d76` image restored mounts and normal eject. Offline FAT checks passed on both volumes. The host counters and FAT checks do not identify the interrupted command or validate individual file contents. [Bench records](../firmware/usb-modes.md#interrupted-file-session-on-aeb4e4a)

| Later experiment | Observed on hardware |
| --- | --- |
| `b6794dc` with the `2976d76` internal driver | Synchronous 32-sector removable transfers worked with both volumes mounted. |
| `eb559f5` | An internal clock of 24 MHz worked with 32-sector removable transfers and single-sector internal I/O. |
| `2f8381e` | Read-only internal caps of 1, 2, 4 and 8 worked, with zero internal writes. |
| `783eec3` | The single-sector control completed. The armed two-sector write trial stalled during disk identification after 37,376 internal bytes had been written. USB repeatedly re-enumerated and the restart cleared the device counters. |
| `c09bdc8` | The separate cooperative removable read experiment substantially reduced read throughput. This was a performance result with single-sector internal I/O. |
| `9fa3a15` | Writable dual-volume sessions with eight-sector internal reads and single-sector internal writes completed with matching checksums and normal ejects. |

The paired-write result makes the internal multiblock write path the strongest lead. In `aeb4e4a`, a failed `write_data` short-circuits the `CMD25` path before `stop_batch`, which would issue `CMD12` and check readiness. The multiblock read path has analogous early return on a data error. The later paired-write trial stalled despite using bounded STOP handling. The available captures cannot distinguish command submission, FIFO transfer, STOP, program busy, controller release or USB reset ordering. [Later bench results](../firmware/usb-modes.md#separate-experiments) [Internal driver and diagnostics](usb-internal.md)

## Reproducible host checks

- `internal_read_failure_preserves_removable_io_and_lun_sense` includes the real player BOT and SCSI state machines with packet and RAM-storage shims. At Full-Speed with both IN submission layouts and at High-Speed, it fails the second sector of an internal read after modifying part of the unpublished bank. The host receives exactly one sector, a zero-length packet and a failed CSW with 512 bytes of residue. A removable read still returns its own data, its sense stays clear, and the internal medium error survives the intervening LUN 0 commands until REQUEST SENSE consumes it. This fixture checks BOT data and sense accounting. Its storage retirement and USB registers are stubs.
- `linked_usb_file_internal_write_failure_preserves_removable_io` executes the unchanged player ELF against the modeled DWC2 and storage controllers at High-Speed. A modeled internal SD CRC error fires 64 FIFO words into the second `CMD24` of a nine-sector LUN 1 write. The host can send all nine sectors and receives a failed CSW with 4,096 bytes of residue. The image contains the first sector and no writes to the seven trailing sectors. The failed sector's contents are outside the assertion. A 33-sector removable read matches its pre-fault bytes before any reset or re-enumeration. The next internal read fails with full residue and REQUEST SENSE reports no medium.
- The existing linked replay also abandons a removable read after the first High-Speed sector, resets the modeled bus, then enumerates at Full-Speed and issues fresh commands on both LUNs. That reset is between USB sectors. It does not interrupt the synchronous controller call. The new linked fault test exercises the media-error path without a reset.

These checks reproduce defined error and reset sequences on the current software. They show that a reported, bounded internal error can retire one LUN while BOT continues on the other. They do not reproduce the original stall, execute either historical ELF, send internal `CMD25`, run macOS mass-storage scheduling, or measure physical FIFO, busy or reset timing. The ordinary File write path uses single-sector internal commands.

The board suite passed all 17 tests. All four linked File tests passed against the supplied ELF. The full host check passed.

## Remaining physical discriminator

The missing evidence is the first failing transaction and its order relative to the first USB reset. Correlate the last CBW and CSW by tag and LUN with the internal command index, FIFO progress, STOP and busy/readiness state, using a shared timeline that survives the required restart. Compare against the same host, media and mount workload on the writable single-sector control. A `CMD25` or its STOP/ready/release path ceasing progress before the first reset would implicate internal storage handling. A reset or endpoint timeout first, while storage commands still complete, would point the investigation toward USB recovery or host timing. The warm [Control snapshot](usb-internal.md#control-snapshot) can help if Control returns. It cannot recover the ordering from a session that needs a ten-second restart. This investigation used no device.

## Commands

Run from the feature worktree. The supplied ELF was used as-is. Its SHA-256 was `217904d214974e256f6055117710a1463893c1f771b5370da02d6451a3e9bd05`.

```sh
cd /Users/joey/Source/EchoLab-060-file
git log --oneline --ancestry-path 2976d76..aeb4e4a
git diff 2976d76 aeb4e4a -- board/src/emmc.rs board/src/bin/player/usb
cargo test --offline --locked -p opendac-board --features player --test usb_file
NANO_RX=/Users/joey/Source/EchoLab/target/player/thumbv7m-none-eabi/release/player \
    cargo test --offline --locked --release -p opendac-sim --lib usb_file -- --ignored --nocapture
./scripts/check.sh
git diff --check
```
