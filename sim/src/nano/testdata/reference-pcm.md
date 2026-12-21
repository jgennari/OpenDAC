# Linked playback references

The `.s16le` files contain FFmpeg 9.0.2 output at the encoded MP3 sample rate
and channel count, including automatic gapless trimming. The 44.1 kHz VBR and
CRC files use the MP3s in `board/tests/fixtures`. For the other mono tracks,
set `rate` to each rate between 8 and 32 kHz in the linked test matrix.

```sh
ffmpeg -f lavfi -i "aevalsrc=0.18*cos(2*PI*313*t)+0.065*sin(2*PI*571*t):s=${rate}:d=0.18" \
  -c:a libmp3lame -b:a 32k "mp3-${rate}.mp3"
ffmpeg -i "mp3-${rate}.mp3" -c:a pcm_s16le -f s16le "mp3-${rate}.s16le"
```

The 48 kHz MP3 adds a right channel of
`-0.13*cos(2*PI*497*t)+0.038*sin(2*PI*829*t)` after the left channel
expression, separated by `|`. Encode this case at 96 kbit/s.

The `.s32le` files were decoded from their matching `board/tests/fixtures`
FLACs with `ffmpeg -i INPUT -c:a pcm_s32le -f s32le OUTPUT`.
The four `flac-RATE-BITS.flac` files were encoded from 4,097 signed
little-endian stereo frames. Frame `i` has left sample
`(i * 197 + 761) % 8009 - 4004` and right sample
`(i * 421 + 1201) % 5011 - 2505`. Encode at the filename's precision and
rate with `ffmpeg -f sBITSle -ar RATE -ac 2 -i INPUT -c:a flac -compression_level 8 OUTPUT`.

The full-volume restart fixture uses the 98,305-frame, 96 kHz, 24-bit
stereo FLAC from the v0.2.7 IRQ replay. Regenerate its wire reference with

```sh
ffmpeg -v error -i restart-96000-24.flac -f s32le restart-96000-24.s32le
```
