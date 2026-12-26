# Internal USB File storage

The internal controller keeps its existing clock selection and single-sector writes. Normal File reads use up to eight sectors at 24 MHz and one at 12 MHz. File open still checks both boot copies after selecting 24 MHz on the supported internal SD card.

## Write batches

`write_batch` delegates one sector to CMD24 and caps CMD25 at two sectors. It sends one FIFO word at a time. A submitted batch always goes through bounded STOP handling, including after a CRC error or short transfer. Success requires the controller to leave busy and CMD13 to report TRAN with READY_FOR_DATA using the assigned RCA. The busy and readiness checks share a 500 ms deadline and a finite poll budget. A failed write can have committed a prefix. The driver retires the session for I/O and never resubmits the write.

The normal USB File adapter never submits a multi-sector internal write. The register fixtures model faults and an accepted write prefix. They do not establish SDMMC1 behavior on a physical card, throughput, dual-volume recovery or USB reset timing. The isolated two-sector write trial stalled on hardware. Keep CMD25 disabled in File. [Internal storage bench history](../firmware/usb-modes.md)

## Diagnostics

`Emmc::diagnostics()` returns a volatile snapshot initialized on every File open. Each bucket reports a saturating sample count, total microseconds and maximum microseconds. Command measures submission through response, FIFO measures the data phase, Busy measures controller idle waits and the write tail after transfer completion, and Ready measures the entire CMD13 readiness operation. Ready includes its nested command and idle samples. The last attempted command and first failure include FIFO progress. The failure also records the interrupt register, controller status and response. A nonissued command can have a stale response register.

A failed identification returns no driver instance. A successful open retains its snapshot through release while the caller holds the driver. Control reporting, retaining a snapshot after dropping the driver, and correlating USB resets belong to the adapter integration. The snapshot lives in ordinary RAM. Forced-restart retention is unverified. The driver writes no diagnostics to storage.

Use `CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --lib emmc::` for the register fixtures. The single-sector diagnostics build passed the offline player memory check with 4,124 bytes free in low RX against the 4,096 byte minimum. This check measures the linked layout. Stack high-water and operation timing require workload measurements.

## Read batches

`read_batch` accepts one through eight consecutive sectors within the selected physical partition. One sector uses CMD17. Larger requests use CMD18 with exact BYTCNT and require the expected FIFO length and clean data completion. CMD12 bypasses the previous-data busy wait even after a data error. A submitted batch that fails retires the driver for I/O while leaving release available. The caller must discard its entire read buffer on failure.

## Control snapshot

After File exit, read Control opcode 0x1f with page number in byte 4. Page zero keeps the four existing volume counters. Pages 1 and 2 report internal operations from identification through release. Each reply echoes the page at byte 57 and gives the File reset or epoch-change count as a little-endian u32 at byte 60, including enumeration. A warm session snapshot is overwritten on the next File exit. Use host logs across power loss.

Four triples of little-endian u32 at byte 8 on page 1 give count, total microseconds and maximum microseconds for command, FIFO, stop and busy. Page 2 starts with the same triples for ready and release. A zero count means no samples. Bytes 32–35 give the argument of the first failed command, or the last command if no failure was recorded. Bytes 36, 37 and 38–39 hold command index, block count and FIFO words. Byte 40 indicates failure. Bytes 41 and 42 give the zero-based phase and failure kind from the driver enums. Bytes 44–55 give raw interrupt, status and response as three u32 values. A missing controller has no snapshot and returns zeroes for those fields. Check page zero for the clock and transfer counts before interpreting a zero report.

## Firmware space

Unused metadata slots now share the zero-valued record used by the snapshot cache. Inserts replace the entire record before advancing the logical length. Live group records retain the missing-performer sentinel. This removes a large initial record template from firmware. Run `cargo test -p opendac-board --lib --features audio-engine-output-irq compact::` to check labels, group order, eviction and cache recovery.

## Read-only internal trial

Send Control report 0x20 with ASCII IRD1 at bytes 4–7 and a sector cap of 1, 2, 4 or 8 at byte 8. Keep the tail zero. Check for opcode 0xa0 and echoed settings. Zero cancels a pending trial. The next File session consumes the selection. Internal storage reports write protection and rejects writes for that session. SD remains writable. Reboot or a later File session restores normal writable operation and the clock-specific read cap. Run `cargo test -p opendac-board --features player --test usb_file` for packet coverage and use the [linked replay](usb-sim.md#linked-file-replay) with a fresh ELF to check 9-sector reads with each cap, including the single-sector tail, both link speeds and automatic eject.
