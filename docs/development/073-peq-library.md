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
When Equalizer opens during SD playback, Imported shows the SD results.
The current page stays selectable while the next page loads. Discovery
on Internal waits until playback stops and the player browser closes.
The combined list then rebuilds from the first page because Internal
profiles can change the sort order. When scanning SD with Files
mounted on Internal, the library parks the
Internal controller before asserting the shared SD reset and reopens it
after SD retirement. This preserves Files' FAT view and catalog cursor.

Back cancels an admitted UI request while it is waiting for storage. A
canceled SD read still retires through its original transport. During SD
playback, confirmed Save, Rename and Delete can use SDMMC1 once buffered
PCM and the remaining track time admit the operation. The scoped adapter
services the current track during eMMC waits. It issues no shared reset,
stops issuing new sector work when its time window closes, and completes
readback of any sector already programmed. It retires Internal before
returning control to code that can reset SD or change ownership.

Save publishes the user profile and its selection together after verified
manifest readback. If admission or I/O fails, the editor offers Retry and
Back and retains the draft. Retry after stopping playback if storage is
busy, or if an imported Read needs a volume other than the playing SD
card. Confirmed selection preferences coalesce in RAM until idle. A
failed preference commit displays SETTINGS UNSAVED in the editor and
retries at idle. Shutdown attempts to flush confirmed mutations and
preferences after playback retires and before power cutoff. A failed
flush blocks cutoff. An interrupted session can recover its last valid
manifest.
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
- Call `Slot::peq_finish_storage` after audio retirement and before
  releasing storage for power cutoff.

The paging and Internal commit tests run on the host.

```sh
CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --test peq_library
CARGO_BUILD_JOBS=2 cargo test --offline --locked -p opendac-board --lib preferences
```

The targeted Thumb compile check verifies the catalog arena bounds.
Run the linked listener test to exercise Save and cold-boot recovery
across virtual SD playback. Physical dual-controller timing and eMMC
programming latency require separate bench qualification.

```sh
CARGO_BUILD_JOBS=2 ./scripts/player.sh build
CARGO_BUILD_JOBS=2 cargo test --offline --locked --release -p opendac-sim   --test nano_endurance peq_listener_flow_during_playback -- --ignored
```
