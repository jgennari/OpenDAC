# OpenDAC v0.2.0 audio baseline

This record pins the Nano HW 1.0.0 comparison at `5db519e` and the separate v0.1.1 Virtual Nano distribution. Keep the local originals and capture logs with the generated JSON. The JSON contains file sizes, hashes, and derived measurements. The recordings and raw logs stay local.

## Firmware and release artifacts

| Artifact | Local location | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| Experimental f15 ELF | `target/launch/f15/menu.elf` | 290,000 | `e6ae5abc089a36edefcb174de025e6c1d5d2184fb36060a42c685aafdce2f73e` |
| Experimental f15 candidate | `target/launch/f15/menu.candidate` | 11,534,336 | `428fcb2c22bbd8678eddc91d8f583495937aa8ce1abe904bd99b2f473e799c1b` |
| Published Virtual Nano v0.1.1 ZIP | `target/epic020/baseline-release/OpenDAC-player-v0.1.1.zip` | 157,952 | `0161fe10168d9207b6036ad14c80fcf5575bf2f3aa0daeae02424525d335e8d2` |
| Published `player.bin` in ZIP | Virtual Nano v0.1.1 ZIP member | 155,648 | `4c7233c1d5ab369021380672e6a789d0346ac8050a3bbdcfee5b02e6ac0fe360` |

The f15 `live-native-full` build links 155,648 bytes at `0x03050000` and leaves 580 bytes before the proof page at `0x03075000`. The offline audit passed. The candidate RX matched the ELF with SHA-256 `06e36a5efa99b7229a03b28a6e89da9c377abec5d9e70c7561f69c51c25773ae`. Both saved Loader replays reached the f15 entry. The [native recipe](native-player-build.md) specifies the experimental build flags.

The v0.1.1 archive matched the published checksum sidecar. Its manifest identifies tag commit `d1f5d25063b992d52776605be97d6c0e71a53dd6` and matches the embedded payload size and hash. Use the [release build and packaging entry points](releases.md#reproduce-packaging-locally) for the distribution. The published ZIP is for Virtual Nano only. [OpenDAC v0.1.1 release](https://github.com/jgennari/OpenDAC/releases/tag/v0.1.1)

## Independent PCM references

FFmpeg and FFprobe 9.0.2 reported the following. Each source is stereo 24-bit FLAC. The reference is interleaved signed 32-bit little-endian PCM at the original rate and channel count, with the 24-bit samples left-aligned. The exact frame count is the decoded byte count divided by eight.

| Local source | Rate | Frames | FLAC SHA-256 | PCM SHA-256 |
| --- | ---: | ---: | --- | --- |
| `target/here/here.flac` | 96,000 Hz | 18,350,080 | `04f36585d35b5593af63e2bf22e835bc43854380da17108ee7af599bb2aac95b` | `40862533d73d2523890f4eeaf64838015d26bbce4aca4dbe600261c1c92761e7` |
| `target/hires/88200.flac` | 88,200 Hz | 14,985,173 | `b141ef66a25bcdf9189b99e612a4b87da4600ccc275262f1ba8d0b052d3eaa4b` | `99ad5fcce9a857b6cd18d1f97357d35fca926e9cc87e63af9dfa3060a53aee17` |
| `target/hires/96000.flac` | 96,000 Hz | 16,416,000 | `261dc1971779743b837a36d1d66b7cd937d25a3f0f07353974e20bf48daf5103` | `e35e6d729eff901a71a6bc29795258b41bd0096a20e88330c3be39d7b870263b` |

All three matched FFmpeg at the modeled DMA boundary on `5db519e`. The host replay reported 38,231 DMA blocks for “Here”, 31,221 for the 88.2 kHz recording, and 34,201 for the other 96 kHz recording. The model checks the submitted slot words against the independent PCM after applying the renderer's slot scaling. The physical “Here” run with owner-reported repetitive crackle still lacks an independent I²S capture. [Native PCM pipeline model](native-pipeline.md)

## Historical timing and direct rearm model

The diagnostic NTM1 word 12 records the longest render service gap while playing. The 32-word I²S TX FIFO holds at most 16 stereo frames at two words per frame. At nominal rate this gives 181.406 µs at 88.2 kHz and 166.667 µs at 96 kHz. Half occupancy gives half that reserve. [Diagnostic word definitions](native-player-build.md#reading-native-status)

| Local capture under `target/launch/` | Rate | Longest render gap | Time beyond nominal full FIFO budget |
| --- | ---: | ---: | ---: |
| `d7anchor.log` | 96,000 Hz | 444 µs | 277.333 µs |
| `d8anchor.log` | 96,000 Hz | 442 µs | 275.333 µs |
| `d8analog.log` | 96,000 Hz | 468 µs | 301.333 µs |

These maxima describe whole gaps between service calls. A DMA completion may occur anywhere within a gap. Actual FIFO occupancy, the time from completion to rearm, and any serializer underrun during the gap remain unmeasured. The d8 whole-track trial completed 16,416,000 frames with zero reported DMA underflows. The f15 full image omits NTM1 and leaves the NTV1 diagnostic FAT read maximum at zero. The historical f15 whole-track log records 7,525,720 of 7,525,720 frames at 44.1 kHz and zero reported DMA underflows, faults, and cleanup errors. [Native trials](native-trials.md#integrated-player)

The d8 muted 88.2 kHz startup failed the cadence guard before source PCM. The final NTV1 snapshot recorded 20,016 µs across 1,920 silent frames, equivalent to 95,923.26 frames/s inferred from DMA completion cadence. The programmed rate for that attempt was 88,200 Hz. Independent LRCK and BCLK measurements remain open. [Playback clocks](playback-clocks.md)

The script also runs a one-boundary timing model of direct DMA. At completion the old block stops feeding the FIFO. The serializer attempts one stereo frame per nominal frame period, with its first slot at completion. Core A services the completion after the injected delay. With 480 source frames staged, the model assumes refill begins instantly at service. It reports completion-to-rearm time, source reserve, and missed serializer slots before service as separate fields. With an empty source the rearm time stays unknown, even if service itself is immediate.

| Rate | Injected delay | Missed slots with 16 FIFO words | Missed slots with 32 FIFO words |
| --- | ---: | ---: | ---: |
| 96,000 Hz | 0 µs | 0 | 0 |
| 96,000 Hz | 444 µs | 35 | 27 |
| 96,000 Hz | 500 µs | 40 | 32 |
| 88,200 Hz | 500 µs | 37 | 29 |

The table assumes a full next block is staged. The timing model isolates an injected deadline miss from source starvation. It omits DMA request threshold and burst behavior, shifter phase, MMIO latency, and the serializer's response to a missed slot. Exact on-target boundary timing, request pacing, serializer continuity and wire clocks remain required. Use a separate diagnostic image for the instrumentation and verify its linked size and behavior independently of f15.

## Reproduce offline

Run from the repository root with Python 3, FFmpeg and FFprobe on PATH, and the original fixtures and logs in place. The download command is optional when the original release ZIP and checksum are already present. The report records an absent release separately and rejects an incomplete or mismatched archive pair. The report streams the decoded PCM without saving it and includes digests of the evidence logs.

```sh
mkdir -p target/epic020/baseline-release
gh release download v0.1.1 --repo jgennari/OpenDAC \
    --pattern 'OpenDAC-player-v0.1.1.zip*' --dir target/epic020/baseline-release
python3 -B -m unittest discover -s scripts -p test_audio_baseline.py -v
python3 -B scripts/audio_baseline.py > target/epic020/audio-baseline.json
```

Use the existing board environment with pyelftools and Unicorn for the independent size, candidate and saved Loader checks. The two Loader captures live under `target/ref/`. The replay script reads the saved stock slot reference identified by the local backup-path file.

```sh
boardpy=target/board-venv/bin/python
f15=target/launch/f15
"$boardpy" -B scripts/verify-player-memory.py "$f15/menu.elf" --profile menu152-player
"$boardpy" -B board/image/nano.py verify "$f15/menu.candidate" "$f15/menu.elf" --profile menu152-player
for raw in target/ref/NANO_*.img.raw; do
    "$boardpy" -B board/image/loader_check.py "$raw" "$f15/menu.elf" \
        --profile menu152-player --reference || exit 1
done
```

Build from an exported copy of the f15 source so ongoing changes in the checkout cannot affect replay results. Run the export and symlink commands once from the repository root. The saved `target/here/replay.rs` derives from f15's `board/tests/native_pipeline.rs` by changing the single-track fixture path to `../target/here/here.flac`, the expected rate and frame count to 96,000 and 18,350,080, and the comparison rate to 96,000. The test retains its original name. Confirm the file exists before running the replay, since the test itself skips a missing fixture.

```sh
source_dir="$PWD/target/epic020/baseline-source"
export CARGO_TARGET_DIR="$PWD/target/epic020/baseline-build"
mkdir -p "$source_dir"
git archive 5db519e | tar -x -C "$source_dir"
ln -s "$PWD/target" "$source_dir/target"
cargo test --manifest-path "$source_dir/Cargo.toml" --locked --offline --release \
    -p echolab-board --test native_pipeline both_originals_match_independent_pcm_at_dma_boundary \
    -- --ignored --nocapture
cargo build --manifest-path "$source_dir/Cargo.toml" --locked --offline --release -p echolab-board --lib
test -f target/here/here.flac &&
CARGO_MANIFEST_DIR="$PWD/board" rustc --edition=2024 --test -O target/here/replay.rs \
    --extern "echolab_board=$CARGO_TARGET_DIR/release/libecholab_board.rlib" \
    -L "dependency=$CARGO_TARGET_DIR/release/deps" -o "$CARGO_TARGET_DIR/here-replay" &&
"$CARGO_TARGET_DIR/here-replay" taylor_matches_independent_pcm_at_dma_boundary --ignored --nocapture
```
