# Nano equalizer integration

The Nano UI exposes its board boundary through `Ui::equalizer()`. Call
`Equalizer::restore` during startup to supply the saved selection and expose
the Equalizer row in Settings, just above Rebuild Library. Back returns to
that row. Keep an invalid row and disable the saved
preference for a missing or changed source. The library shortcut remains an
optional caller through `Ui::open_equalizer`. The USB DAC keeps its controls and
shows skipped when PEQ has been requested.

- Consume `take_engine_request` after input and asynchronous UI results. It
  coalesces edits by revision. Publish `set_engine` after application at a block
  boundary. Supply the effective trim, attenuation requirement, risk, and actual
  clip telemetry. A preference ID authorizes persistence after acknowledgment.
  When toggling a preference, use the last saved profile for that ID. Draft
  changes and compare are transient.
- For requests with `allow_increase == false`, retain stronger safety attenuation.
  Keep the previous state on a rejected replacement and suspend output if a
  fault prevents safe retention. For unmatched compare use the lower of wet trim
  and zero, retaining any stronger attenuation. Enable in-field audition through
  `set_live_preview` once those engine constraints are available. The preview
  can be cancelled with a new revision of the previous profile.
- Consume `take_curve_request` off the playback callback. Supply 124 response
  samples before preamp, in dB tenths. Frequency at column `x` is
  `20 * 10^((x - 2) / 41)` Hz. Supply the marker columns with
  `2 + round(41 * log10(hz / 20))`. Report only completed samples for the
  corresponding revision. The UI drops superseded results and draws a dotted
  zero while data for a new output rate is pending.
- For `list_request`, resolve a stable anchor before choosing a window. `Rows`
  uses indices in the UI menu, so physical rows in Imported or My Presets
  begin at index 1. Return the three-row window around the resolved index,
  with the nearest full window at either end. Labels are zero-terminated
  or fully occupied byte arrays. Supply a short volume tag and a filename
  suffix that distinguishes collisions. Keep storage metadata and validation
  outside the OLED rendering path.
- Service `take_storage_request` asynchronously. Return matching tokens,
  `Preset` for reads, saves and renames, and `Done` for rescan and delete.
  For save with a blank name assign the next free User number. Report an
  error with a short reason and optional line number. The UI retains the
  draft and the failed operation for retry. Transitions to a new saved
  selection require verified writes.
- Tick and render through the existing UI methods. Engine, curve and storage
  reporting methods return whether the presentation needs a redraw. Pending
  scans and focused filenames also use elapsed UI time.

Run `CARGO_BUILD_JOBS=2 cargo test -p opendac --lib ui::` for the OLED and
navigation tests. The [integrated checks](../verification/v073-peq.md) cover
Virtual Nano and digital playback on the device. The physical UI checks
used the USB framebuffer mirror. OLED health and analog output remain open.

## Device loop

The foreground coordinator runs while idle and between local playback audio
service iterations. The first iteration primes retained attenuation while the
new route is muted. A failed prime requests native stop through the normal
retirement path. The device observes rate zero after retirement so that even a
same-rate restart primes a fresh renderer. Signal tools use their existing
unfiltered route. USB streaming and file sharing run outside the coordinator.
The DAC header renders the skipped badge from the UI preference.

Use `CARGO_BUILD_JOBS=2 cargo test -p opendac-board --test peq_control` to check
priming, retirement, retained trim and graph generation on the host. Use
`CARGO_BUILD_JOBS=2 ./scripts/player.sh build` to link the Nano player and CAL
module.

The device restores the preset selection after the RAM proof and forwards
acknowledged preferences to the preset store. It services library requests
from the idle Control loop and at the local playback input cadence. Native
media owns playback-sector arbitration and retires auxiliary storage before
audio start or media close. Returning from verified USB File retirement
invalidates the import scan.
