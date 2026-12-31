# Nano PEQ foreground library

The board library lists user presets from a fixed cache of the 16 Internal
records. It reads imported presets from direct `/EQ/*.txt` entries. An
import row contains its identity, name and validation result. Applying an
import reopens the original and confirms its length and content fingerprint.
A file's first failing source line is included when the parser reports one.

Imported lists use overlapping four-row pages sorted by case-folded name,
volume and path fingerprint. The scanner counts and validates the whole
directory, including entries outside the cached page. Navigating outside
the cached page requests a new pass. The page cache, FAT cursor, 2 KiB
text buffer and one auxiliary FAT mount live in the unused catalog arena
tail, bounded at compile time. The music catalog keeps all its records.

During playback the SD volume can perform one cooperative discovery step
after audio input service and PCM reserve admission. The decoder cannot
claim an outstanding discovery sector until it completes or retires.
The auxiliary volume and synchronous Internal operations wait for idle.
When scanning SD with Files mounted on Internal, the library parks the
Internal controller before asserting the shared SD reset and reopens it
after SD retirement. This preserves Files' FAT view and catalog cursor.

Back cancels a pending read while its transport retires. A queued Save,
Rename or Delete holds its UI token until the Internal
commit has verified or failed. Saves can commit a user profile and its
selection together. An applied built-in or imported preamp is stored in
the selection manifest. Confirmed selection preferences coalesce in RAM
until idle. An interrupted session can recover the last completed manifest.
On startup, an imported selection stays bypassed until its persisted
volume, path and file fingerprints match. Entering the editor before that
check finishes leaves the selection awaiting an explicit choice.

## Device integration

- Call `Slot::peq_boot` after successful runtime RAM proof.
- Forward the acknowledged device control preference to
  `Slot::peq_preference` with its ID, profile, enable state and policy.
- Call `Slot::peq_service` in Control mode at idle and on the paced device
  playback service. Include its dirty flag in the panel refresh. The
  normal native media loop performs eligible discovery I/O.
- Call `Slot::peq_rescan` when USB File mode returns ownership. Path
  identity is checked even when a row is still cached. Use
  `Slot::peq_quiesce` for exclusive handoffs that bypass `Slot::close`.
- A failed preference commit can be exposed via
  `Slot::peq_preference_failed`. The request stays queued for idle retry.

The paging and Internal commit tests run on the host.

```sh
CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --test peq_library
CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --lib preferences
```

The targeted Thumb compile check verifies the catalog arena bounds.
Playback deadlines, the shared reset handoff and programming latency
still require simulator and physical qualification.
