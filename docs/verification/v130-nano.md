# v1.3.0 playback screen qualification

On 2027-01-02 one USB-powered Echo Nano HW 1.0.0 ran the standard
[playback screen build](../development/130-playback.md) from clean commit
`fb1554e5d02f943bd11568324461a1231881ad28`. The 11 MiB primary SHA-256 was
`87d8dfb1c2d7cd7f53c1ccd369c8ecf27a2c47a1e3d349c759d4328cda42872d`.
The operator confirmed an empty jack. USB Control drove the player.
Keep the firmware manifest, ELF, captures, readbacks and replay receipts
private. These results cover digital observations on this unit.

## Screen replacement on the Nano

During 44.1 kHz FLAC, open Settings, select Equalizer and press Back.
Then choose Display → Wheel position. Change Left to Right, confirm,
exit Settings, reopen Display and verify Right. Restore Left. Return
to the library and use Play to return to Now Playing, then Back to stop.
The preference round trip and both module identities passed. The
minimum ready audio reading fell to 2,176 µs later in this session,
after navigation back toward Player. No missed deadline was reported.
This is a narrow observed reserve. The samples cannot attribute it to a
specific transaction or guarantee worst-case timing.

Run the following two workloads in separate 60-second windows with
one HID client. Capture NTV1 with monotonic timestamps. During active
playback, browse back to Home, select Settings, turn to Equalizer, and
repeat Select and Back twice. Collect OVL1, PRF1, PEQ1, playback status
and the mirrored OLED at each step. Compare IDs, lengths and CRCs with
the installed PLY1 store. Return to Player and press Play to show Now
Playing. Stop before the final idle stack query or allow the WAV to end.
Analyze the physical replies using [offline replay](player-qualification.md#reproduce-offline).

| Workload | NTV1 samples | Advancing pairs | Minimum ready during swaps | MSP / PSP / CAL peak B |
| --- | ---: | ---: | ---: | ---: |
| SD, 96 kHz 24-bit FLAC then two 44.1 kHz tracks | 207 | 153 | 30 ms | 112 / 7,216 / 3,320 |
| Internal, 48 kHz 16-bit stereo WAV to EOF | 233 | 104 | 52 ms | 112 / 7,216 / 3,200 |

Both reports passed with an empty crash record, no reported playback
faults, underflows, missed deadlines or cleanup errors. PEQ1 showed
two active Wet sections during the swaps. The final SD report describes
the last 44.1 kHz track. Use the in-session samples for 96 kHz.

| Renderer | Bytes | CRC32 | SD 96 kHz load ticks | Internal 48 kHz load ticks |
| --- | ---: | --- | ---: | ---: |
| EQ | 8,080 | `3a8c55fa` | 487,574 / 523,487 | 456,250 / 456,276 |
| Settings on Back | 6,270 | `7c4a7722` | 382,513 / 362,819 | 357,056 / 357,051 |

The first Settings view reused an already checked image. Each replacement
reported ready 1 and error 0. The 48 MHz counter measures elapsed load
and validation including intervening service work. It does not measure
the longest period without audio service. USB reports and visible screens
support execution on the device. Byte-level checks of execution memory,
corruption handling, exact I²S continuity and ten active sections were
[Virtual Nano tests](../development/130-playback.md#playback-acceptance-on-the-rebalanced-link).

USB File exposed both media. A temporary 6,144,044-byte WAV matched
before eject and on remount after playing all 1,536,000 frames. The
test removed only that file and ejected both volumes after each mount.
Control returned automatically both times. The internal root list
[uses a fixed SD CARD title](../../board/src/library/player/folders.rs#L794)
even after selecting Internal Storage. This predates the overlay change.
The file existed only on internal storage. PRF1 reported SD read timing
unavailable for this workload.

## Host and browser

The host suite and all 18 distribution checks passed without skips.
All 27 artifact digests matched. The standalone player, ZIP member and
private candidate were identical. The sustained FLAC replay matched
10,243,548 frames. Native playback had zero underruns.

Before the browser queue adjustment, one Chromium 151 FLAC run had
a 173 ms gap. With the updated browser queue, both distribution runs
on Chromium 151.0.7922.34 passed 30-second WAV and FLAC playback,
controls, v1.2 import and v1.3 restoration. Minimum FLAC queue reserves
were 143 and 135 ms. A separate Chrome 159.0.8154.113 run passed with
177 ms of minimum FLAC reserve. These runs preserved the 300 ms pause
limit and zero-underrun checks. Slower hosts can still fall behind.

## Installation and rollback

The C262 Loader reported 983,040 sectors. Two full reads confirmed
the [v1.2 primary](v120-nano.md) and original factory secondary.
Following [deployment](../deploy.md), the bench wrote the v1.3 primary
with the header last, restored the saved v1.2 primary for a separate
boot and reinstalled v1.3. Each write had full preimage and postimage
checks on both slots. Each first reset returned to Loader. Both slots
were compared again before the next reset reached USB Control. The
factory secondary remained byte-identical throughout.

Settings showed no PLY1 identity on v1.2 and the expected Settings
identity after reinstalling v1.3. A 440 Hz Signal Tools run loaded
the sustained SIG1 image (5,410 B, CRC32 `74afd48c`), retained it
through pause and resume and reported inactive on stop. The final
USB check showed Home with Player selected, health flags 3 and an
empty crash record.

These are USB-powered boots. Battery cold boot remains open. With
an empty jack, disconnect USB, shut down, wait five seconds, start on
battery and verify Home, Settings and Equalizer before reconnecting USB.
Check the crash record on return. The rollback used a responsive player.
Recovery after early failure or interrupted writes, electrical output
and analog gaplessness remain unqualified. See [recovery](../recovery.md).
