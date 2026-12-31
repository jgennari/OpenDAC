# Ten-band PEQ verification

The private v0.7.3 test build at `8de70b8` passed
`./scripts/build-dist.sh --verify --version v0.7.3` with all 18 checks
and no skips. One desktop run measured 301.829 ms for Play-to-pause against a
300 ms limit. The full rerun on the same commit measured 241.433 ms
and zero underruns. A previous build had one desktop underrun.
The host suite passed separately with `./scripts/check.sh`. The Nano results below
cover digital playback only.

## Build and Virtual Nano

Both macOS and Linux links left 4,300 bytes before the high page against
a 4,096-byte minimum. The CAL mirror used 45,160 bytes and the Core A
extension used 37,140 of 40,960 bytes. The linked playback matrix reached
112/4,096 bytes MSP, 7,200/8,192 bytes PSP and at most 3,824/8,192 bytes
on CAL.

Minimum ready audio from PRF1 during the linked ten-section FLAC cases
was as follows. These figures describe the tested fixtures.

| Rate | Off, 16-bit FLAC | Ten sections, 16-bit FLAC |
| --- | ---: | ---: |
| 44.1 kHz | 110,294 µs | 71,111 µs |
| 48 kHz | 101,333 µs | 65,333 µs |
| 88.2 kHz | 55,147 µs | 35,555 µs |
| 96 kHz | 50,666 µs | 32,666 µs |

For paired runs against one ELF, set `NANO_RX` to its absolute path and run
`NANO_PEQ_OFF_MATRIX=1 cargo test --release -p opendac-sim --test peq_matrix -- --ignored --nocapture`.
The streaming 96 kHz 24-bit stress case reached 50,666 µs Off and
32,666 µs Wet. Bypass matched every FLAC and WAV word. Both MP3 streams
matched their pinned decoder checksums and remained within three PCM16
steps of FFmpeg.

At 48 kHz WAV reached 46,666 µs Off and 52,000 µs Wet. Converted MP3 reached 57,458 µs Off and 49,458 µs Wet. The 96 kHz
SD case read 913 sectors with ten sections and 823 Off before switching to 44.1 kHz. Peak DSP time
allocated to a 480-frame block was 108,210 of 240,000 equivalent ticks
at 96 kHz. See the [renderer limits](../development/073-peq-renderer.md).

Host tests covered [PCM, response and trim](../development/073-peq-dsp.md),
[imports](../development/peq-profiles.md) and interrupted
[preset writes](../development/073-peq-storage.md). Linked tests exercised
list and graph selection for all ten slots, distinct gain edits and readback, dry comparison, undo, save and
restore, USB reports and same-rate gapless playback. The IRQ chain path now
leaves the direct transport's block-age check to that transport.

## Initial Nano digital observations at `53c3262`

A single HW 1.0.0 Nano running v0.7.1 received the private verified
primary image after both rollback images were checked. Full 11 MiB slot
readbacks matched the candidate and the unchanged secondary respectively.
The first reset returned to Loader and a second reset started Live.
The jack was empty throughout. UI observations came from the USB mirror.

- **60-second capture.** SD FLAC16 at 44.1 kHz crossed a same-rate track
  boundary with ten sections active before sampling. Editing slot 10
  advanced the retired revision from 34 to 36. The final report showed
  revision 36 Wet with ten sections, 96,507 µs minimum ready audio,
  1,440 minimum published frames, zero missed deadlines and zero
  underflows. The unavailable-publication counter saturated at 255.
  The [qualification](player-qualification.md) verdict was **fail**.
  The pre-existing OLED health flag was missing at both endpoints.
  Playback was still active at the end so the idle stack query was separate.
- **Headroom.** The first run registered 139 PCM clips while editing
  a −4 dB low shelf and a −0.5 dB peak at zero preamp. The UI showed CLIP.
  With manual attenuation (−3.2 dB displayed), the count stayed at 139
  through the ten-section edit and capture. A frequency response estimate
  cannot guarantee transient peaks will fit. No internal rails were hit.
- **Repeat with retained attenuation.** Starting from Flat Off, apply Bass
  Reduction and add nine 1 kHz cuts of −0.5 dB. Change slot 10 to −0.8 dB,
  select Imported → Rescan three times and compare dry then wet.
  PEQ1 showed ten sections at revisions 69 and 71 and Dry at 70.
  No files were listed. At stop after 4,389,120 frames, clips, rails,
  missed deadlines, faults and underflows were all zero. Worst decoder
  and SD times were 294 and 10,257 µs. Minimum ready audio was 96,507 µs.
  Both idle SD01 queries showed MSP 112 B and PSP 7,176 B used.
  The crash record was empty. Drafts were discarded and Flat Off saved.
  The running session retained −3.3 dB safety trim.

Repeat with a healthy OLED.
Physical save interruption and loaded analog response, levels and switching
transients remain unverified. Keep raw captures and install artifacts private.


## Controlled transient test

The host test `bass_reduction_full_scale_reversal_clip_telemetry` settles
opposite full-scale samples on the two channels, then reverses polarity.
The 44.1 kHz profile combines Bass Reduction with a −0.5 dB, Q 1 peak at
1 kHz. Output clip counts matched the independent double-precision
reference. No internal rails were hit.

| Trim | Reference peak relative to full scale | Clipped samples |
| --- | ---: | ---: |
| 0 dB | 1.355819 | 76 |
| Auto −1.1 dB | 1.194543 | 42 |
| Manual −3.2 dB | 0.937998 | 0 |

Auto adds a 1 dB margin to the estimated frequency response. Transients
can exceed it. This controlled example demonstrates a mechanism for
clipping with cuts. It does not reconstruct the source of the 139 events.

## Populated SD and 96 kHz playback

The first build completed 17,280,000 stereo frames of generated FLAC16.
It counted six macOS metadata files as invalid imports alongside the six
profiles. Later pages stayed blank during playback until Internal could
scan at idle. The follow-up build excludes AppleDouble files and
publishes SD pages independently. A linked pause and restart test caught
an unnecessary rescan at playback start. Moving that rescan to Sound entry
restored the original test without changing its deadline.

The verified `8de70b8` candidate replaced only the primary. Both full
slot readbacks matched their intended images. The first reset returned
to Loader and the second booted Live. In the USB mirror, Imported showed
six profiles and zero bad rows. Each had ten Peak cuts of −2 dB at Q 1
with −6 dB preamp. The stereo test tones used 397 and 683 Hz at 320
counts peak per channel.

During 96 kHz SD playback, three rescans and navigation between the first
and last pages kept playback advancing. Applying the sixth profile
retired revision 2. Editing slot 10 to −2.5 dB retired revision 4.
Dry and Wet retired revisions 5 and 6. A graph preview changed slot 01
to −2.4 dB and undo restored −2 dB at revision 8. Discarding the draft
restored ten active sections at revision 9.

The final 60-second capture included natural EOF at exactly 17,280,000
of 17,280,000 frames and the idle stack query. PEQ1 reported settled Wet
at 96 kHz with all ten sections. The digital checks showed no clips,
internal rails, underflows, deadline misses, crash record or cleanup fault.
The overall verdict remained **fail** because the OLED health bit was
absent before and after playback. The DAC was available with ID 431310.

| Measurement | Value |
| --- | ---: |
| Worst decoder / SD read | 153 / 3,274 µs |
| Minimum ready audio | 30,000 µs |
| Minimum published / ring plus staging | 1,440 / 2,880 frames |
| Peak DSP slice / block | 44,465 / 155,246 ticks at 48 MHz |
| Unavailable publication observations | 255 (saturated) |
| MSP / PSP / CAL stack use | 112 / 7,200 / 3,320 B |

Flat was saved with EQ disabled. The session retained −6 dB safety trim.
Cleanup verified all seven temporary files byte for byte and removed
the fixtures, their AppleDouble metadata and both new directories.
No analog measurement was attempted.

## Post-service guard feedback at `a17e0cb`

This revision supersedes the build measurements above for development.
The physical results still refer to the earlier images. Core A now
[reports DMA retirement](../development/073-peq-renderer.md#timing-and-arena-limits)
after service, including codec volume callbacks. The host regression
`peq_playback_feedback_tracks_dma_retirement_across_worker_handoff`
covers startup, cumulative frames, pause, rebuffer and drain.

Both toolchains left 4,124 bytes before the high page, 28 bytes above the
minimum. The Linux Virtual Nano streaming FLAC24 case at 96 kHz had
34,000 µs minimum ready audio with ten active sections and 38,000 µs
with EQ off. Both reported zero missed deadlines. All three linked
gapless tests passed.

The linked Stop test now checks GPIO hold duration and both USB replies.
At the one-second check it permits a follow-up only for closing phase 3,
requiring phase 4 by 1.10 s from wheel enqueue in that case. Diagnostic
runs first observed completion at 1.091 s on the previous image and
1.090 s on the updated image.

The host suite passed. Desktop Play-to-pause measured 306.141 ms against
300 ms on the first full attempt after the test change. The unchanged
rerun measured 277.366 ms with zero underruns and passed all 18 checks.

### Linked guard integration

The guard patch from `b33f8a0` is present as `a85d273`. Later changes
include queued PCM in the feedback so that a full reserve tolerates DMA
jitter. On the verified macOS ELF at `a17e0cb`, the 30 linked dual-core
tests and all three PEQ matrix tests passed. The normal streaming FLAC24
test retained ten Wet sections at 96 kHz with 32,666 µs minimum ready
audio. The corresponding host run passed 23 decode-core tests and the
retirement handoff test. One test requiring private originals was ignored.

A separate temporary Virtual Nano probe used the
[PEQ matrix](../../sim/tests/peq_matrix.rs) seed and its 98,305-frame
96 kHz stereo FLAC24 fixture alone. It read NTV1 then PEQ1 after each
500,000-instruction slice, draining the host and collecting I²S words.
After the first Wet sample past 10,000 retired frames, the probe used
`hold_playback_foreground(12_000)`, ran 400,000 instructions and ended
the rollover replay before the same queries, eleven times. It then
resumed normal slices until EOF.

- Revision 1 changed from ten Wet sections to zero sections in Skip.
  The first observed Skip was at 57,600 retired frames. The final 40,961
  stereo frames matched a settled −6 dB trim-only engine on both channels
  after discarding the low eight bits for the 24-bit reserve. All frames
  retired with zero missed deadlines and underflows.
- The guard cannot supply PCM while Core A is stalled. In separate
  overload trials, 14 holds of 13 ms caused fault 24 with an underflow at
  54,720 frames, and 12.5 ms holds caused an earlier underflow. These are
  synthetic scheduling experiments, not physical Nano measurements or a
  guaranteed stall tolerance.
