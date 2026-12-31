# OLED navigation during playback

Hidden-bank transitions send up to six OLED bytes per foreground pass. When playback has fewer than two spare PCM blocks, an in-progress hidden-bank transfer sends one byte before yielding to audio and storage. The player waits for reserve before rendering a new navigation frame. Fresh input can replace an unfinished hidden-bank update while the previous frame remains visible. It samples the wheel at each staged byte boundary and services audio inside each burst. Periodic meter updates retain the single-byte cadence with more frequent audio service. The display switches banks only after the final page has been sent. The bus edge delays and ACK checks are unchanged.

Settings cards and value editors use the same hidden OLED bank as Home when multiple pages change. Single-page updates stay on the visible bank. Settings transitions and scrolling still need verification during playback and on the physical display.

## Virtual Nano

On the 44.1 kHz FLAC fixture, elapsed simulated milliseconds from input enqueue to the first complete destination screen were:

| Transport | Wheel across page | Wheel within page | Rocker including 45 ms hold |
| --- | ---: | ---: | ---: |
| Playing | 146.50 | 142.00 | 211.75 |
| Paused | 140.50 | 133.75 | 202.50 |

For comparison, v0.5.11 took 209.75 and 208.50 ms for the two playing wheel steps, and 203.50 and 195.25 ms when paused. The earlier paused probe matched the list rows. The regression test also checks the paused header. It allows 180 ms per wheel step and another 45 ms for the rocker hold. It rejects partial transitions, sampled audio gaps, nonzero paused samples, faults and underruns.

With Rust and the flac CLI installed, run from the repository root:

```sh
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release -p opendac-sim --test nano_endurance flac_navigation_latency -- --ignored --exact --nocapture
```

To repeat on a qualified device, play a track in Files, hold the wheel to browse, and turn through a folder page boundary. Repeat after pausing from Now Playing. Physical display latency and audio continuity still need hardware measurements.

## Menu boundaries

Run `cargo test -p opendac --lib ui::` to check Home, Tools and Settings on the host. The tests cover wheel turns past both ends, Previous and Next at the edges, and returning to the focused tool with Back. They exercise both Settings layouts, with and without the music library.

## Files storage selector

The SD Card and Internal Storage rows use the same nine-pixel highlight as Artists and Albums. The host tests in `cargo test -p opendac --lib ui::` check both selections, including the four clear corner pixels.

## Nano menu checks

On December 28, 2026, USB Control captured OLED frames on one HW 1.0.0 Nano with the audio jack empty. On `5c914ca`, turning past either end of Home, Tools or Settings left the highlight in place. The USB power icon stayed visible in Library, the sine editor and Settings. Rebuild Library showed more letters before scrolling, and the Auto Power Off heading fit beside the icon.

On `3b4c825`, both Files choices had a nine-pixel highlight with four clear corners. The USB power icon stayed visible. Full primary readback matched the candidate and the stock secondary was unchanged. The 48 kHz sine test paused, resumed and stopped with zero reported underflows. The final Home frame matched the boot frame. These checks used digital reports. Physical button input, SD playback and analog output were outside this run.
