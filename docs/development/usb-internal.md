# Internal USB File storage

The internal controller keeps its existing clock selection and single-sector commands. File open still checks both boot copies after selecting 24 MHz on the supported internal SD card.

`Emmc::diagnostics()` returns a volatile snapshot initialized on every File open. Each bucket reports a saturating sample count, total microseconds and maximum microseconds. Command measures submission through response, FIFO measures the data phase, Busy measures controller idle waits and the write tail after transfer completion, and Ready measures the entire CMD13 readiness operation. Ready includes its nested command and idle samples. The last attempted command and first failure include FIFO progress. The failure also records the interrupt register, controller status and response. A nonissued command can have a stale response register.

A failed identification returns no driver instance. A successful open retains its snapshot through release while the caller holds the driver. Control reporting, retaining a snapshot after dropping the driver, and correlating USB resets belong to the adapter integration. The snapshot lives in ordinary RAM. Forced-restart retention is unverified. The driver writes no diagnostics to storage.

Use `CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --lib emmc::` for the register fixtures. The single-sector diagnostics build passed the offline player memory check with 4,124 bytes free in low RX against the 4,096 byte minimum. This check measures the linked layout. Stack high-water and operation timing require workload measurements.

## Read batches

`read_batch` accepts one through eight consecutive sectors within the selected physical partition. One sector uses CMD17. Larger requests use CMD18 with exact BYTCNT and require the expected FIFO length and clean data completion. CMD12 bypasses the previous-data busy wait even after a data error. A submitted batch that fails retires the driver for I/O while leaving release available. The caller must discard its entire read buffer on failure.
