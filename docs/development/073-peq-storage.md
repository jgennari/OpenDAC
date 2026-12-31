# Internal PEQ storage

The player stores PEQ data on the checked Internal FAT32 partition. The
store owns hidden `ODPEQ00A.BIN` and `ODPEQ00B.BIN` commit records and
`ODPEQ01A.BIN` through `ODPEQ16B.BIN` preset records. Each file occupies
one 512-byte sector. Provisioning requires a free root entry and a free
cluster in the bounded allocator's sample. There are 16 logical preset
slots. The FAT directory or allocation limit can be reached earlier.
Provisioned pairs can be updated without allocating more space.

Each little-endian record carries a schema magic, generation and checksum.
A manifest contains the active source identity, enable preference,
headroom policy and exact generation and copy of each live preset. A
preset has an immutable ID, a 32-byte UTF-8 name field, ten bands, preamp
and an optional original reference. A shorter name is zero-padded. Names
must be distinct under ASCII case folding. The original reference retains
the UI ID, medium, volume and canonical-path fingerprints, byte length and
content fingerprint. A rename leaves that reference intact.

The writer uses mirrored FAT checks and rejects duplicate names, long-name
shadows and direct root aliases. On creation it programs and verifies the
data, updates and checks the allocation metadata, then publishes the
directory entry. A stopped allocation can leave an unreachable cluster.
The checked allocator does not repair FAT metadata or extend the root.
Use this store only on the checked stock partition, through the existing
Internal partition-relative I/O driver.

The newest valid manifest determines visibility. An update prepares the
inactive preset copy, rereads the entire sector and compares it with the
expected bytes. It commits the inactive manifest last and verifies it the
same way. A delete clears the reference in the manifest and leaves the two
data copies available for later reuse. Deleting a selected preset requires a
committed disable first. Deletion clears that selection. A reused slot gets
a new ID. A corrupted referenced preset fails to load with the saved
selection still available. There is no automatic replacement selection.

Call the adapter in `board/src/bin/player/media/peq_store.rs` from the
quiescent foreground scheduler with Control session ownership. Propagate
errors to the pending request and preserve the draft for retry. Open a new
store for each attempt after a mutation failure. Publish success only after
readback and device retirement. If programming completed and confirmation
was lost, reopening may recover the newly committed manifest. A storage
failure that damages both copies or their shared FAT metadata can require
repair. The checksum detects accidental damage.

Startup can resolve a built-in or user profile locally. Keep an imported
selection bypassed until discovery independently validates the exact
source reference. The scheduler owns confirmation and playback safety
transitions. Imported files are read separately, with their bytes preserved.

Run the FAT transaction tests from the repository root.

```sh
CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --lib preferences
```

The tests run against a sparse stock-geometry FAT image with simulated
stopped writes and partial programming. These are host checks. Physical
power interruption and programming latency are separate bench checks.
