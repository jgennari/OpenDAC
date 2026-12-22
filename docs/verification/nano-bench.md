# Echo Nano unloaded playback routine

Use this check on HW 1.0.0 to exercise SD playback, Live Signal Tools and USB Control in one boot. Keep the audio jack empty and USB power connected. The default finish is Home with playback stopped. Shutdown requires a physical reset to resume playback, so agree on that test separately.

[Worked v0.4.0 report](v040-nano.md) · [Copy the report template](#report-template)

## Before the run

1. Identify the unit, installed build, SD card and intended firmware. Record the starting state and save any existing crash evidence before resetting the device. Confirm the jack is empty. Use a known 96 kHz track with an expected frame count, a second track for automatic advance and a 44.1 kHz track for rate changes.
2. For a new bench build, run `./scripts/build-dist.sh --verify` from the repository root. Check `target/dist/manifest.json` for the expected commit, dirty state, checksums, verification status and skipped private checks. Keep the candidate, replay receipt, backups and raw logs private. The public raw `.bin` download is for emulator use only until v1.0.0 hardware qualification.
3. Skip installation if the intended image is already running. Before writing, confirm authorization and follow [deployment](../deploy.md) and [recovery](../recovery.md). Verify the Loader identity and transport. Preserve rollback inputs and full readbacks of both slots. Check both preimages before writing and both full readbacks afterward. Require the intended primary and unchanged secondary. Stop on any mismatch.
4. Connect to [OpenDAC Live](../simulator/connected-device.md). Record the mirrored Home screen, DAC ID, health flags, uptime and size proof. Confirm the expected route and volume limit. Use one USB client at a time. Close the mirror before running standalone commands.

```sh
cargo run --offline --locked -p opendac-sim -- --device-health
cargo run --offline --locked -p opendac-sim -- --device-size
```

## What to capture

Use a HID client for the additional [USB Control reports](../../src/device_protocol.rs). These are 64-byte payloads. Request bytes 0–3 hold version 1, opcode and a little-endian 16-bit sequence. Zero unused bytes. Check reply length, version, opcode, echoed sequence and any signature. A host API may require an extra leading zero for the unnumbered report ID.

| When | Request | What to record |
| --- | --- | --- |
| Before and after | [Crash read](crash.md#read-and-clear-over-usb-control) `0x1a` and [power status](../firmware/power.md#player-shutdown-over-usb-control) `0x1c` with selector 0 | Save any breadcrumb without clearing it. Expect PWR1 Running and unblocked. |
| Before playback | [Route query](../firmware/hardware-player-build.md#reading-native-status) `0x15` with byte 4 set to `0xff` | NTC1 mode 2 for the standard codec IRQ bench build. |
| Throughout playback and after Stop | [NTV1](../firmware/hardware-player-build.md#reading-native-status) `0x14` | Timestamp each sample. Words 0–3 give phase, rate, credited frames and expected frames. Require zero first fault, DMA underflows, cleanup error and renderer detail in words 4, 6, 9 and 12. The legacy `--device-dma` command queries a different monitor. |
| After stopping Music and Tools | [SD01](../../board/src/bin/player/device/usb_control.rs) `0x11` with byte 4 set to 1 | Reply `0x91` carries MSP and PSP watermarks in bytes 56–59 and 60–63 as little-endian byte counts. This request is unavailable during active playback. |

## Playback and controls

1. Open **Player → Files** and play the 96 kHz track with Auto Advance on. Confirm phase 2 and advancing frames. Poll more frequently near EOF to catch the final count before the next session replaces it. Record whether the expected count was observed and the next track started. If the count was missed, repeat with Auto Advance off and restore the setting. Stop with Back and check phase 4.
2. Return Home. Open **Tools** and play a 48 kHz sine tone. Edit frequency and volume, then restore both. Pause and compare two frame counts a second apart. The count should hold, then advance after resume. Stop and check phase 4.
3. Reopen Music without rebooting. Switch from 96 to 44.1 kHz and back with Previous and Next. Check the rate and fresh frame counts each time. Lower and restore volume, pause, resume and stop. Record the final counters.
4. Return to Home with Player selected. Compare the framebuffer with the initial one. Repeat the health, crash and power checks, and capture the stack watermarks. Record any unexpected uptime reset.

If a required report fails, counters stall during playback, a fault appears or USB drops unexpectedly, stop playback if possible and preserve the last observations. Mark incomplete checks explicitly. Keep [simulator results](metrics.md), digital observations and [analog measurements](analog-evidence.md) separate.

## Report template

**[Version] on [unit and revision] — [Passed / Failed / Incomplete].** [Date, commit, power source, jack state, controls used and final device state.]

| Check | Result | Evidence |
| --- | --- | --- |
| Installation and boot | | Build identity, slot checks if written, USB health and route |
| SD playback and advance | | Track, rate, credited/expected frames, next track and Stop |
| Music → Tools → Music | | Tone edits, paused and resumed counts, restart |
| Mixed rates and controls | | Rates, volume, pause and Stop |
| Final state | | Home, health, crash and power status, MSP/PSP |

Close with the sample count, fault and underflow totals, any exceptions and what was left untested. Keep raw evidence in the private bench record.
