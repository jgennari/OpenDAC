# Nano MP3 playback

The `live-player` menu opens MPEG-1, MPEG-2 and MPEG-2.5 Layer III files
from a FAT32 card. Folders shows the filename. Files, Artists and Albums use
complete ID3v2.3 or ID3v2.4 ASCII and UTF-8 text frames from the initial
sector. The catalog uses the filename when those fields are absent or use
another encoding. The player skips the full ID3 header, including large
artwork tags. It supports standard constant and variable bitrates and checks
MPEG frame CRCs when present. Free-format framing is outside the supported
formats.

Playback feeds stereo PCM16 at 48 kHz, linearly interpolating other sample
rates and duplicating mono. Elapsed time uses samples sent to I²S. Xing,
Info and VBRI counts supply the duration. A Xing or Info tag with
LAME-compatible delay and padding also trims the decoded output. Files
without frame counts use the initial bitrate to estimate duration.

The decoder reserves 30,056 bytes of the existing 37 KiB frame arena and uses
the shared 32 KiB PCM ring and 2 KiB FAT cache. It compiles the Apache-2.0
OpenCore/microMP3 source with no heap or C++ runtime dependency. During
synthesis, the Nano keeps signed mantissas within ±8191 and scales each
channel's filter history by a shared power of two. The Q16 window's largest
absolute coefficient sum is 178,946, so a full window sum and rounding bias
fit in a signed 32-bit accumulator.

See the [vendor provenance, license and notices](../board/vendor/pvmp3/README.md).

## Offline verification

Link the integrated firmware with `scripts/live-size.sh --player`. To replay
the short VBR track and both three-second CRC-protected CBR tracks on the
modeled Nano, run the following against the linked ELF.

```sh
target/board-venv/bin/python -B board/hello/live_mp3_verify.py \
  target/live-player-verify/thumbv7m-none-eabi/release/menu --case all --sd-us 1100
```

The host tests verify sample counts, tags, mono duplication, truncation,
PCM checksums and FIFO checksums. Set `ECHOLAB_TEST_MP3_FFMPEG` to enable the
independent quality check, which compares native FFmpeg output resampled
with the same interpolation. The two sustained fixtures must each stay
within 3 PCM16 LSBs, with at most 1 LSB RMS error.

```sh
ECHOLAB_TEST_MP3_FFMPEG="$(command -v ffmpeg)" \
  cargo test --offline --locked -p echolab-board --features live-player \
  --test mp3_decode -- --nocapture
```

The test files contain original synthetic tones. To regenerate them, run
these commands from the repository root using FFmpeg with libmp3lame and
the LAME CLI. The tests pin the decoded checksums of the checked-in files.

```sh
ffmpeg -nostdin -v error -y -f lavfi \
  -i 'aevalsrc=0.3*sin(2*PI*440*t)+0.1*sin(2*PI*880*t)|0.25*sin(2*PI*660*t):s=44100:d=0.62' \
  -c:a libmp3lame -q:a 3 -id3v2_version 3 \
  -metadata title='MPEG PULSE' -metadata artist='Fixture Artist' \
  -metadata album='Fixture Album' -metadata album_artist='Fixture Group' \
  -metadata track='7/11' -metadata disc='2/3' board/tests/fixtures/mp3-pulse.mp3

ffmpeg -nostdin -v error -y -f lavfi \
  -i 'aevalsrc=0.3*sin(2*PI*440*t):s=22050:d=0.14' \
  -c:a libmp3lame -b:a 48k -write_xing 0 -id3v2_version 0 \
  board/tests/fixtures/mp3-mono.mp3

scratch="$(mktemp -d)"
ffmpeg -nostdin -v error -y -f lavfi \
  -i 'aevalsrc=0.19*sin(2*PI*110*t)+0.13*sin(2*PI*261.6*t)+0.05*sin(2*PI*2341*t)|0.16*sin(2*PI*146.8*t)+0.1*sin(2*PI*392*t)+0.06*sin(2*PI*3021*t):s=44100:d=3' \
  -c:a pcm_s16le "$scratch/long.wav"
for kbps in 128 192; do
  lame --silent -p -b "$kbps" --id3v2-latin1 --tt 'MPEG PULSE' \
    "$scratch/long.wav" "board/tests/fixtures/mp3-crc-$kbps.mp3"
done
rm -r "$scratch"
```
