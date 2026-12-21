# v0.2.1 Music rocker navigation

In v0.2.1, Previous and Next move the highlight by one entry in Music browse lists. In Folders, the same tap crosses the eight-entry FAT page boundary. Now Playing uses the rocker to skip tracks, and holding the wheel still goes Back.

The v0.2.2 display groups four rows at a time and keeps one-entry navigation. OpenDAC Live mirrors the running firmware, so older builds may show only the selected label. [Library navigation](../development/music.md#library-navigation)

## Reproduced behavior before v0.2.1

The standalone Music browser advanced five rows per rocker tap and clamped at the edge of the loaded window. A further tap crossed the FAT page boundary. Four consecutive Next taps from Gracie reproduced the reported selections.

| Input | Page / row (zero-based) | Highlight after load |
|---|---:|---|
| Open Music | 0 / 0 | Gracie Abrams |
| Next | 0 / 5 | Taylor Swift |
| Next | 0 / 7 | Josiah and the Bonnevilles |
| Next | 1 / 0 | Maggie Rogers |
| Next | 1 / 3 | The Head and the Heart |
| Next again | 1 / 3 | The Head and the Heart |

From Head, Previous landed at absolute rows 8 → 7 → 2 → 0 (Maggie → Josiah → Hozier → Gracie). Three wheel detents from Gracie reached Mumford & Sons. Josiah ends the first window and Maggie starts the second. That build drew only the selected entry, which explains why the intermediate entries appeared absent. See the local FAT inventory at `target/sd-inventory/paths.json`.

## Input paths

| Surface | Route and behavior |
|---|---|
| Native desktop and web simulator | The screen-relative left/right ends hit Previous/Next in both orientations. Mouse and web touch use the same press/release route. Brackets emit Previous/Next on release and ignore keyboard repeats. A long rocker press emits one event on release. A wheel/Return hold emits Back at 550 ms and consumes Select. Arrows, scroll and wheel drag emit signed Rotate events. [Hit targets](../../sim/src/panel.rs#L86) · [Gestures](../../sim/src/input.rs#L53) · [Dispatch and keys](../../sim/src/main.rs#L451) · [Touch routing](../../sim/src/main.rs#L704) |
| Live mirror | The native HID worker and browser WebHID send the same 64-byte feature request, opcode 2, with input byte 6 for Previous, 7 for Next, or 1 plus the signed little-endian count for Rotate. Each exchange writes once and polls for the matching reply. The browser and desktop can discard input that overflows the queue or expires while waiting. The deterministic skip reproduces with one accepted request per tap. The firmware routes decoded input to Tools, then the mounted Music slot and `Folders::input_serviced`. [Wire codec](../../src/device_protocol.rs#L81) · [Native worker](../../sim/src/device/worker.rs#L319) · [WebHID loop](../../sim/src/device/web.rs#L302) · [Firmware HID handler](../../board/src/bin/menu.rs#L1445) · [Tools](../../board/src/bin/menu/tools.rs#L35) · [Media](../../board/src/bin/menu/media.rs#L378) |
| Local firmware emulator | The same simulator controls reach the guest. The virtual bus drives ADC counts 125/35 for Previous/Next for 45 ms, followed by 45 ms released. It implements Back as a 575 ms wheel GPIO pulse. The loaded guest decodes these as physical controls, so the loaded firmware determines browse behavior. [Guest dispatch](../../sim/src/firmware_ui.rs#L48) · [Virtual ADC/GPIO](../../sim/src/nano/bus/input.rs#L65) |
| Physical OpenDAC firmware | With `rocker`, the menu samples ADC1 nominally every 10 ms. Three matching samples establish each level. Stable release emits exactly one event, with no repeat or special rocker hold. GPIO2.1 Play inhibits the ladder. Wheel select/Back use the GPIO decoder with 10 ms debouncing and a 550 ms hold threshold. Idle and active playback polling both route accepted rocker events to Tools. [Wiring evidence](adc.md) · [Ladder](../../board/src/adc.rs#L14) · [Idle polling](../../board/src/bin/menu.rs#L545) · [Playback polling](../../board/src/bin/menu.rs#L837) · [Native playback polling](../../board/src/bin/menu.rs#L988) · [Wheel decoder](../../board/src/controls.rs#L111) |

## Implementation and regression

`Browser::list_input` now uses ±1 for Previous and Next in folder and metadata lists. `Folders::input_serviced` uses the prior edge to advance or rewind the FAT cursor. The regression mounts a synthetic copy of the 12-folder layout on the linked player, asserts every displayed title in both directions, checks both endpoints, and verifies that holding the wheel returns to the parent folder. The release player CI runs this regression with the other linked Nano tests. [List input](../../src/ui/music.rs#L559) · [Folder edge handling](../../board/src/library/player/folders.rs#L256) · [Linked regression](../../sim/tests/nano_endurance.rs#L636) · [Release packaging](../releases.md#tagged-player-and-website)

The standalone library chooser already handles Previous/Next one row at a time. Home, Tools, settings and tone presets have their own mappings. Standalone Now Playing keeps track skip and wrap within the captured queue, with wheel rotation adjusting volume. The experimental native playback guard can suppress rocker commands while the native stream owns the queue on non-engine builds. Preserve that existing policy in this fix. The separate `library::Player` path has different edge rules. Live Music uses `Folders`. [Root and playback handlers](../../src/ui/music.rs#L497) · [Menu rocker mapping](../../src/ui/mod.rs#L277) · [Native playback guard](../../board/src/bin/menu/media.rs#L378) · [Other Player](../../board/src/library/player.rs#L908)

The offline Live acceptance clients use wheel rotation for browse steps and Previous/Next on Now Playing. When reading the v0.2.2 list frame, use the row marked by `>` to identify the selection. The original FAT and virtual OLED traces are under `target/spikes/top-button-navigation/`. Physical rocker timing, WebHID runtime, and taps during an unfinished page load remain for device acceptance.
