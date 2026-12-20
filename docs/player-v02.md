# v0.2 player test build

The target for v0.2 is a complete SD album on HW 1.0.0 with uninterrupted playback, clean Stop and a working restart. The short tests here cover individual parts of that goal.

## First build identity

| Local artifact | SHA-256 |
| --- | --- |
| Linked ELF | `54db983644b5fa002a53ce184287dabe24736160f938777921a8d0f6b06caadf` |
| 152 KiB RX segment | `e1816f4134ee429bb04c294a7d64cee84a11510746afb69fc2b8ed6656f024e9` |
| Packed primary slot | `d51fba6688162fa0899bc46da3990290fa6ab8d26dccc612ab60c89f860bba68` |

## First build and offline reproduction

Run `./scripts/live-size.sh --player` for the [memory checks](player-budget.md#linked-live-player-memory-qualification), codec and USB scenarios. Repeat the slower SD case and the Virtual Nano tests with the same ELF.

```sh
elf=target/live-player-verify/thumbv7m-none-eabi/release/menu
target/board-venv/bin/python -B board/hello/live_flac_verify.py "$elf" \
  --profile menu152-player --cadence --cd --sd-us 1700
cargo test --release --offline --locked -p echolab-sim --test nano --test nano_endurance -- --ignored
```

The first build uses bounded FLAC batches of up to 2 KiB, checking for pending USB control requests at each 512-byte boundary. The decoder specializes the narrow LPC predictor for orders 5 through 8. Both 44.1 kHz replays matched all 62,416 output frames with zero modeled FIFO misses. At 1.1 ms SD delay the lowest PCM reserve was 4,218 stereo frames. At 1.7 ms it was 2,320. A separate Stop during decode at 3.15 ms delay reached the USB status stage in 3.30 modeled ms with no subsequent sector command. The short MP3 replay delivered 29,760 frames with zero modeled FIFO misses.

Virtual Nano ran the short FLAC, WAV and MP3 fixtures twice in order, returning to the browser after each pass. MP3 audio started at 132 million instructions, beyond the original test timeout of 120 million. Each pass reached the browser at 166 million instructions. The [shutdown replay](shutdown-v02.md) covers a separate codec model and the smaller Live menu.

## Reading the player diagnostics

The 64-byte Live PCM1 reply keeps the previous fields. The integrated player uses the final 12 bytes for little-endian diagnostics. Offsets include the four-byte Live header.

| Offset | Type | Measurement |
| --- | --- | --- |
| 52 | u16 | Current queued stereo frames |
| 54 | u16 | Minimum active reserve excluding pause and end drain |
| 56 | u32 | Longest elapsed FLAC frame decode in µs, including reads and service |
| 60 | u32 | Longest successful sector read in µs since mounting the volume |

The two durations can overlap. The sector maximum includes browsing. The 24-bit counter wraps after about 350 ms at 48 MHz. A zero timing field can also mean no completed measurement. PCM fault 41 means the software queue ran dry. Media error 2 alone cannot identify a failed SD read.

## Nano digital test

On December 19 the [guarded installer](deploy.md) verified both stock backups and the golden Live recovery pair. The previous primary matched `6d5e125a…`. Full readback matched the packed image above, and the secondary remained stock `20e597ab…`. After two Loader resets the Nano returned on the original USB port with Home checksum `584c2f94`, DAC ID `431310`, flags 2, RX code `2d16e975` and scratch `99187dc5`. Battery cold boot, physical stack high-water and Loader entry from the new player remain untested.

With headphones and speakers disconnected, the [short probe](../scripts/player_probe.py) matched the saved Files bitmap before sending one Play. The 11,149,440-frame SD FLAC reached 75,789 output frames (1.58 seconds at 48 kHz) versus 31,207 on the previous image. The minimum active reserve fell from 4,151 frames to 83 and then zero. The longest recorded decode took 90,747 µs. The longest sector read took 3,105 µs and maximum refill took 5,667 µs. Minimum hardware FIFO occupancy was 13 words.

The first failure sample showed media status 2. A subsequent read after teardown showed PCM 41, codec 0, timed shutdown 1 and Live flags 0. Audio locked out and no further Play was sent. The new probe captures a delayed read after an error so the final codes are visible. Timed shutdown leaves physical completion and analog behavior unverified. Local evidence is in `target/deploy/slots-kpo4g_34/` under `health.json`, `flac-test.log` and `after-test.txt`.

## Second build

| Local artifact | SHA-256 |
| --- | --- |
| Linked ELF | `3806d62338176008a68d265af2e677e64ccd878280443ee4277f3eb03a72af09` |
| 152 KiB RX segment | `4f34f94ac9f0463d07effeefba938f24ae2029e257f668f8337438aae81dc2bb` |
| Packed primary slot | `c9a21334c434f3fe26ffad2682284a63da86c42cae621a41f0a29460f2516103` |

The second build batches common Rice residuals within a single predictor partition. Escapes, long codes and partition changes go through the general decoder. The file reader allows two polls per refill visit and still checks for USB requests after each poll. The change uses 616 additional bytes, leaving 356 bytes below the proof page.

| Modeled CMD17 delay | First build | Second build |
| --- | --- | --- |
| 1.1 ms | 4,218 frames in reserve | 4,967 frames in reserve |
| 1.7 ms | 2,320 frames in reserve | 4,511 frames in reserve |
| 2.1 ms | PCM 41 at frame 49,040 | 4,201 frames in reserve |

Reserves are the lowest during active playback. All three second-build runs matched 62,416 stereo frames with zero FIFO deadline misses. The build and install checks now exercise the 2.1 ms case. The model advances SysTick in fixed increments before playback and switches to instruction timing at first PCM. The reported 346,400 µs maximum includes prefill near timer rollover and cannot serve as a steady-state decode benchmark. Use the exact frame counts and reserve measurements for this comparison.

The second build acknowledged Stop in 3.30 modeled ms during a 3.15 ms read-delay scenario. No further sector command followed. The 128 and 192 kbps CRC MP3 fixtures each delivered 144,000 stereo frames with zero modeled FIFO deadline misses. Each used 3,592 of 4,096 stack bytes. Virtual Nano passed both album runs, manual Stop and restart, and removal and reinsertion with the same linked ELF.

## Nano retest

The first player returned to Loader over Live. Full readback of the second primary matched `c9a21334…` and the secondary again matched stock. Loader returned to Player Home with DAC ID `431310`, flags 2 and the same RX152 and scratch results. The [native simulator](virtual-nano.md) copy `menu152-player-4f34f94ac9f0463d.bin` matched the second RX digest.

One authorized retest used the same SD track with outputs disconnected. At 2.928 seconds after Play the last sample before Back showed 117,227 frames, 3,056 queued frames, a 720-frame minimum reserve and no errors. The host requested Stop at its three-second limit. The next report showed 123,260 frames (2.57 seconds of PCM), a minimum active reserve of 151 frames, minimum FIFO of 13 words, media 0, PCM 35, codec 163 and timed shutdown 0. The difference between elapsed time and PCM duration includes startup. The longest measured decode took 89,869 µs and the longest sector read took 3,104 µs.

The [TX path](../board/src/bin/hello/ack/route.rs) reported a hardware underrun. The [cleanup path](../board/src/bin/hello/ack/id/rx/amp.rs) retained that code and set bit 7 for unconfirmed shutdown. Recovery bytes `01010000000000001a0000` show the emergency status check failed to arm, zero completion polls and receiver cleanup code 26. Live returned flags 0. No further playback was attempted. Local evidence is in `target/deploy/slots-opuu_9h2/` under `health.json`, `flac-test.log` and `after-test.txt`.

The queue did not report starvation in this run. Its declining reserve leaves sustained throughput open. The last clean sample and first fault straddle Back. To isolate the cause, capture TX status before accepting Back, at entry to drain and before codec cleanup. Keep the lockout until shutdown can be verified. See [shutdown evidence](shutdown-v02.md).

The [offline Stop investigation](player-stop.md) reproduces a catalog-size-dependent service gap in this ELF and tests deferred browser restoration. The [physical retest](player-stop.md#physical-files-retest-on-hw-100) used the deferred-restore build.
