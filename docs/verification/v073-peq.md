# Ten-band PEQ verification

The private v0.7.3 test build at `53c3262` passed
`./scripts/build-dist.sh --verify --version v0.7.3` with all 18 checks
and no skips. An earlier host real-time run had one underrun. The isolated
retry and the complete rerun passed without changes. The Nano results below
cover digital playback only.

## Build and Virtual Nano

Both macOS and Linux links left 5,252 bytes before the high page against
a 4,096-byte minimum. The CAL mirror used 45,160 bytes and the Core A
extension used 37,092 of 40,960 bytes. The linked playback matrix reached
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
The streaming 96 kHz 24-bit stress case reached 38,000 µs Off and
32,666 µs Wet. Bypass matched every FLAC and WAV word. Both MP3 streams
matched their pinned decoder checksums and remained within three PCM16
steps of FFmpeg.

At 48 kHz WAV reached 46,666 µs Off and 52,000 µs Wet. Converted MP3 reached 49,458 µs in both modes. The 96 kHz
SD case read 915 sectors before switching to 44.1 kHz. Peak DSP time
allocated to a 480-frame block was 108,210 of 240,000 equivalent ticks
at 96 kHz. See the [renderer limits](../development/073-peq-renderer.md).

Host tests covered [PCM, response and trim](../development/073-peq-dsp.md),
[imports](../development/peq-profiles.md) and interrupted
[preset writes](../development/073-peq-storage.md). Linked tests exercised
list and graph selection for all ten slots, dry comparison, undo, save and
restore, USB reports and same-rate gapless playback. The IRQ chain path now
leaves the direct transport's block-age check to that transport.

## Nano digital observations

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

Repeat with a healthy OLED, populated card scans and high-rate sources.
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
