# Experimental engine menu verification

> These original build commands refer to the retired standalone engine profile. The linked replay can still be used with a saved compatible ELF. [Active builds](build-map.md)

Run from the repository root with the board Python environment (pyelftools and
Unicorn), a local Thumb toolchain, the saved Loader references in `target/ref`,
and `flac` on PATH for the synthetic fixtures.

```sh
export CARGO_TARGET_DIR="$PWD/target/epic020/verify-build"
scripts/native-player.sh build --engine
target/board-venv/bin/python -B board/hello/live_engine_verify.py \
  "$CARGO_TARGET_DIR/package-engine/menu152-player.elf"
```

The build recipe checks the Nano memory layout, replays the saved Loader inputs,
and verifies the packaged candidate. The menu verifier prints the SHA-256 of
the exact ELF it executes. It boots the linked Cortex-M3 image, enumerates the
modeled Live USB interface, opens an in-memory FAT32 library, and sends the
normal menu Play input. Use repeatable `--case` flags to run selected rows.
`--flac24 PATH` substitutes a stereo, native-rate 24-bit FLAC with a known
frame count that fits the replay fixture's limit of roughly 32 MiB.

| Case | Fixture | Required result |
| --- | --- | --- |
| `flac16` | Synthetic 44.1 kHz stereo, 8,193 frames | Refuse an incompatible handoff. With a valid handoff, execute the linked Core B startup and retire it after a DMA attach conflict. |
| `flac24` | Synthetic 96 kHz stereo, 8,193 frames | Refuse a changing RX mirror without switching APLL. Execute and retire the linked worker after a DMA conflict. Quarantine when retirement cannot verify the Core B clock gate. |
| `wav` | 48 kHz stereo PCM16, 48,000 frames | Reach native DMA attach with Core B held in reset and its RX mirror untouched. Reject a late attach conflict and restore the inherited I²S route and idle clock. |
| `mp3` | Tagged 44.1 kHz stereo `mp3-pulse.mp3` | Reach native DMA attach through linked Core B startup at 44.1 kHz. Retire the worker and restore the inherited I²S route and idle clock after a conflict. Admission reports 27,342 gapless output frames. |

These scenarios check Live diagnostics, SD transfer cleanup, stack bounds,
preservation of the terminal result through menu input, and the modeled
quarantine behavior. The DMA conflict occurs after quiet preflight and
before playback starts. The replay covers admission and failure teardown.
PCM fidelity through EOF, Back during active playback, physical clock
accuracy, and uninterrupted DMA during SD and USB traffic require separate
evidence. Likewise, the modeled replay cannot explain the audible crackle on
the Nano or qualify the original 96 kHz/24-bit track on hardware.

The replay splits a Unicorn Thumb translation after the linked PMU reads if
Unicorn reports stale IT state there. The split preserves the ELF code and
lets the Cortex-M3 model execute the next instruction from the architectural
state. The card model accepts a second identification transcript after a
powered-down controller reset, which can occur when Back reopens the library.

The paced digital WAV replay exercises codec setup, 24 MHz SD streaming,
the exact PCM and partial final DMA block, and the silent tail after EOF:

```sh
target/board-venv/bin/python -B board/hello/live_engine_play_verify.py \
  "$CARGO_TARGET_DIR/package-engine/menu152-player.elf"
```

Its 9,617-frame fixture exceeds the PCM reserve. The replay uses unity gain in
digital-only mode and checks terminal NTV1, CAL parked and clock restoration.

## Recorded runs

The duration and SD arbitration increment passed all seven scenarios on ELF
SHA-256 `5691f6b0f4b57149b8a6582aa9cc31b8a43215fc023d145e1236ad6f034c799f`.
It left 4,880 bytes before the RX high page. The linked MP3 admission reported
27,342 output frames and the WAV admission kept Core B parked. The largest
observed Core A stack use was 3,688 of 4,096 bytes while browsing. The paced
WAV replay on this ELF transferred all 9,617 exact stereo frames, then
retired the partial block and silent tail with zero underruns and no CAL
launch.

All seven earlier scenarios also passed on the 152 KiB engine ELF with SHA-256
`9102b6f9f936fd0aeaf77cb3e496afa2f749c72c8f2a9a010659d6631b83fcd7`.
The independent build produced byte-identical ELF and candidate files and
left 6,028 bytes before the RX high page. The FLAC replay measured a peak
Core A stack use of 3,648 of 4,096 bytes while browsing. This measurement
covers the replay workload.
