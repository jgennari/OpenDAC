# SCSI BOT command parsing

`board/src/bin/player/usb/bot.rs` parses 31-byte USB mass-storage command block wrappers for two direct-access LUNs: 0 for SD and 1 for internal storage. The CBW parser rejects other LUNs, reserved flags, malformed signatures and invalid CDB lengths.

The caller supplies `sectors` and `writable` for the selected LUN to `Command::action`. The parser returns read and write LBAs and block counts, `Prevent(bool)`, `Eject`, or `Sync` for the transport and media layer to execute. READ(10/12), WRITE(10/12/16), capacity, inquiry, request sense, test unit ready and mode sense are decoded here. Write requests check medium presence, bounds and write protection. Mode sense reports the supplied write-protection state. The parser does not perform media I/O or maintain a prevent-removal latch.

Run `cargo test -p opendac-board --features player --test usb_file` to exercise the firmware packet state machine with RAM disks. Tests check both FIFO sizes, independent disks, sync and ejection, short packets, a reset during a write, and mismatched transfer lengths.

The transport stages eight 64-byte packets before committing one sector. Acknowledgement follows synchronous media completion. A failed write stops the command, preserves the uncommitted residue and reports a medium error. An interrupted multi-sector write can leave an already completed prefix on disk. Eject every mounted volume before disconnection to let the host flush its filesystem cache. A bus reset discards the current partial sector without relinquishing host ownership.

After a sector fails during a validated multi-sector WRITE, the transport consumes the remaining declared OUT packets without issuing further media writes. The failed status includes all uncommitted bytes. Short packets and invalid transfer lengths still trigger phase-error handling. The RAM disk test injects faults at both positions of a two-sector write and checks the next command on the other disk.
