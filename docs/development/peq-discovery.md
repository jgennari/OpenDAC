# Cooperative PEQ discovery

The player can ask the foreground reader to scan both Internal and SD
independently of the current Files view. Each scan looks for one case-insensitive
`/EQ/` directory and considers its direct `.txt` files. Discovery skips macOS metadata files with the `._` prefix.
Names use the validated FAT long name or the short alias. A full name is available when the worker emits
a row. The caller can retain a bounded window of rows keyed by location, count
the accepted and rejected events, and restart a scan to fetch another window.
Scan events follow directory order.

The maximum input is 2,048 bytes. The worker reads into caller-owned storage
using one FAT, directory or data operation per poll. Validation runs in a
separate poll and uses the [shared text parser](peq-profiles.md). Scan validation
uses 48 kHz, so every supported center is below Nyquist. Selected imports use the
actual output rate and can return the parser's explicit missing-preamp state.
Empty, oversized, corrupt-chain and invalid text files produce rejected rows.
The worker performs no writes.

## Scheduler contract

- Queue each mounted source using `Reader::rescan`. A selection preempts
  background work after any outstanding transfer clears. If a scan is
  interrupted, it restarts and emits `Started` again so the caller can refresh
  its row window. Cached rows and focus belong to the caller.
- Use a separate generation for each volume. Increment it after removal,
  replacement or exclusive sessions that can change the FAT. Retire an
  outstanding transfer before canceling or invalidating its job. Call
  `Reader::retired` after successful transport retirement so the cursor can
  issue the same read again. Give import results to the confirmation flow only
  when they belong to the current selection and generation.
- Poll only after admitting background I/O and checking that it owns the
  outstanding transport operation. `Reader::pending` indicates the discovery
  cursor still owns its last asynchronous step. The caller supplies the FAT
  mount and buffer. It must establish and release reader sessions independently
  of the Files selection. An inactive source can wait for idle access. The
  existing synchronous Internal transport needs a separate timing and ownership
  proof before use during playback.
- Import rewalks the root and EQ listing, checks the volume identity and file
  length, then checks the fingerprint of every original byte before returning
  parsed parameters. Duplicate matching paths make the request ambiguous. The
  FAT serial, optional SD card ID, source, ASCII case-folded full path
  fingerprint, length and content fingerprint survive changes to cluster
  placement and short aliases. These fingerprints detect ordinary media edits.
  The worker hands back a candidate for the caller to confirm and apply.

From the repository root, run
`CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --lib fat::`.
The tests cover fragmented directories and files, a retry during a long-name
sequence, the one-sector poll bound, separate volume identities, ambiguous
directories, rejected rows, removal, obsolete generations and same-length
content changes.
