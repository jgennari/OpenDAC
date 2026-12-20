# Experimental native player at 152 KiB

From the repository root, run the opt-in recipe for the Nano's local native FLAC player.

```sh
./scripts/native-player.sh build
./scripts/native-player.sh check
./scripts/native-player.sh build --full
./scripts/native-player.sh check --full
```

Use a Rust toolchain with the `thumbv7m-none-eabi` target and the locked Cargo dependencies already cached. The recipe uses `target/board-venv/bin/python` with pyelftools and Unicorn. Set `PYTHON` to an absolute interpreter path to use a different environment. It reads saved `target/ref/NANO_*.img.raw` Loader references and the pinned stock `slot-0.bin` from the absolute directory recorded in `target/usb/backup-path`. These inputs are local files.

Both variants use the `menu152-player` profile. The default `live-native` build omits MP3 to leave extra room below the high proof page. `--full` selects `live-native-full`, which includes MP3 and uses tighter LLVM inlining and unrolling thresholds, machine outlining, and safe identical code folding to fit. Use the existing release build and package entry points for the release player.

| Variant | Directory under `target/launch/build-recipe` | Outputs |
| --- | --- | --- |
| Default | `package/` | `menu152-player.elf`, `menu152-player.candidate` |
| Full | `package-full/` | `menu152-player.elf`, `menu152-player.candidate` |

Build runs the linked memory audit and the pinned NandBoot2 handoff checks, packages the Live ELF, prints file SHA-256 values, and checks the candidate against its ELF. Check repeats the memory audit, Loader handoff checks and candidate comparison on the saved pair without rebuilding. The Loader model checks the loaded RX bytes, stack pointer, vector-table address and reset target. It stops at the application entry.

## Playback and qualification modes

Native playback selects stereo 24-bit FLAC at 88,200 or 96,000 Hz from the local SD library. Both experimental builds boot in Live Control with native digital-only mode selected. Digital-only still drives I²S to the codec while keeping PCM muted and the headphone stage down. The separate USB DAC mode accepts 48 kHz PCM16, and USB File exposes the card read-only. See [USB modes](usb-modes.md) and [native session](native-session.md).

CALB is the separate Core B bring-up probe. The monitor's TXD1 trial sends finite silent blocks with disconnected I²S pads. It uses the inherited 48 MHz parent. The integrated player streams real FLAC with the boosted APLL profile, so the monitor checks and the offline package checks do not qualify sustained playback, native clock measurements, or output behavior. See [Core B qualification](core-qualification.md), [CAL handoff](cal-handoff.md), [DMA trial](dma-trial.md), and [native trial results](native-trials.md).

The original recordings are `target/hires/88200.flac` and `target/hires/96000.flac`. Check the files independently of firmware or the playback model.

```sh
for rate in 88200 96000; do
    file="target/hires/$rate.flac"
    metaflac --show-sample-rate --show-channels --show-bps --show-total-samples "$file"
    flac -st "$file" || exit 1
done
```

Both originals lack a STREAMINFO MD5, so the integrity check covers FLAC decoding and frame checksums.

## Reading native status

Live reports use version 1 and a little-endian sequence at bytes 2–3. NTC1 is the mode report. Its read-only query uses opcode `0x15`, byte 4 equal to `0xff`, and zero padding. Reply `0x95` carries `NTC1` at bytes 4–7, the mode at byte 8 (`1` digital-only, `0` experimental audible), and the result at byte 9 (`0` success, `1` busy). The qualification mode is `1`.

The read-only NTV1 query uses opcode `0x14` and zero padding from byte 4. Reply `0x94` carries `NTV1` at bytes 4–7, then fourteen little-endian `u32` words at byte 8. The local control helper prints these in index order.

| Word | Meaning |
| --- | --- |
| 0 | Phase. 0 idle, 1 opening, 2 playing, 3 closing, 4 finished, 5 failed, 6 quarantined, 7 retiring storage and clocks |
| 1–3 | Rate in Hz, completed source frames, total source frames (0 if unknown) |
| 4–6 | First fault, DMA submission count, DMA underflows |
| 7–8 | Maximum main service gap in µs, Core B worker status |
| 9–11 | Cleanup error, longest input service in µs, input service calls |
| 12–13 | DMA or renderer detail, worker or startup detail (bit 31 marks timed shutdown on a finished session) |

Cleanup error `11` is a DMA abort timeout and leaves the player quarantined. Read the original DMA detail as `stats[12] & 0xff` and the last halt gate as `(stats[12] >> 8) & 0xff`. Gate 0 has no recorded stage. Gates 1–11 are, in order, natural silent drain, suspend acknowledgement, DMA FIFO empty, channel disable, I²S request disable, serializer stop, I²S clear self-reset, I²S FIFO empty, TX underrun clear, DMA event clear, and DMA global config restore. Older captures without halt-gate instrumentation cannot identify the stage from cleanup error 11 alone.
