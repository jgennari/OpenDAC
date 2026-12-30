# SD bench fixtures for v0.6.0

Run from the repository root with Node.js 22 or later and FFmpeg with
`libmp3lame`. The verification command also needs FFprobe.

```sh
mkdir -p target
node scripts/bench-fixtures.mjs target/060-fixtures
node scripts/tests/bench-fixtures.test.mjs target/060-fixtures
```

Choose a fresh destination under an existing parent. The generator refuses
an existing directory and prints the destination on success. It writes
`manifest.json` beside `media/`. The contents of `media/` are the SD payload
for the operator's [player qualification procedure](../verification/player-qualification.md).
Both commands work on local files and require no connected player.

The audio comes from FFmpeg's synthetic sine source at 440 Hz in mono or in
the left channel and 660 Hz in the right channel. The input peaks are
approximately −40 and −42 dBFS, respectively.

## BENCH

The directory is flat and uses uppercase 8.3 names. For each six-second
pair, the A file is mono and the B file is stereo.

| Files | Source format | Duration |
| --- | --- | --- |
| `01A.MP3`, `01B.MP3` | MP3 8 kHz | 6 s |
| `02A.MP3`, `02B.MP3` | MP3 11.025 kHz | 6 s |
| `03A.MP3`, `03B.MP3` | MP3 12 kHz | 6 s |
| `04A.MP3`, `04B.MP3` | MP3 16 kHz | 6 s |
| `05A.MP3`, `05B.MP3` | MP3 22.05 kHz | 6 s |
| `06A.MP3`, `06B.MP3` | MP3 24 kHz | 6 s |
| `07A.MP3`, `07B.MP3` | MP3 32 kHz | 6 s |
| `08.MP3` | MP3 44.1 kHz stereo | 45 s |
| `09.WAV` | PCM16 WAV 48 kHz stereo | 45 s |
| `10.FLA` | FLAC 96 kHz stereo, 16-bit | 45 s |
| `11.MP3`, `12.WAV`, `13.FLA` | Incomplete MP3, WAV and FLAC headers | Reject |

The player recognizes `.FLA` as the [8.3 FLAC extension](../../board/src/library/player.rs).
Select bad-header cases individually. Each should reject playback without
crediting frames. Use a valid track afterward to check recovery.

## ALBUM

Open the folder with Auto Advance enabled and start at `01.WAV`. The
sequence is 48 kHz stereo WAV, 24 kHz mono MP3, 48 kHz stereo FLAC and
44.1 kHz stereo MP3. Each track is two seconds long. The first three share
48 kHz output. The final entry changes output to 44.1 kHz and exercises the
rate-change restart. Let the queue reach EOF, then select `01.WAV` again
and replay in the same boot.

## Frame counts and verification

Each manifest path is relative to `media/`. The source count is the
number of sample frames at the file's native rate, with one frame per
sample instant across all channels. The output count is what to compare
with native player playback telemetry. The seven lower MP3 rates convert
to 48 kHz and each six-second track credits 288,000 output frames. The
45-second 44.1 kHz MP3, 48 kHz WAV and 96 kHz FLAC credit 1,984,500,
2,160,000 and 4,320,000 output frames, respectively.

For MP3, the generator reads the Xing or Info count and LAME-compatible
delay and padding from the encoded file. The [firmware](../../board/src/mp3.rs)
skips the tag frame. The encoded audio count is the tag count multiplied
by 1,152 samples for MPEG-1 or 576 for MPEG-2 and MPEG-2.5. If encoder
padding is at least 529 frames, firmware trims encoder delay plus 529 at
the start and encoder padding minus 529 at the end. Otherwise it uses
zero trim at both ends. Converted output counts round up after multiplying
by the output rate and dividing by the source rate.

The Node.js test independently probes the format and channels, decodes
every valid file to check exact frame counts and peak levels, checks
rejection of the incomplete headers, and checks that a second run
refuses the destination. The repository's [linked Virtual Nano tests](../../sim/README.md)
exercise lower-rate MP3 playback and mixed-format EOF and restart
with the linked player ELF.
