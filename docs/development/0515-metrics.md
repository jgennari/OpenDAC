# v0.5.15 player metrics

Send a 64-byte Control HID report with version `1`, opcode `0x21`, a
little-endian 16-bit sequence at offset 2, and zero bytes from offset 4.
The reply echoes the version and sequence, uses opcode `0xa1`, and places
`PRF1` at bytes 4–7. The four little-endian `u32` values start at byte 8.
Bytes 24–63 are zero. `UINT32_MAX` means that no sample is available.

| Offset | Value | Measurement |
| --- | --- | --- |
| 8 | Worst decoder time in µs | Longest individual FLAC or MP3 decoder poll on Core B. Includes decoder-side input copies and PCM work inside the poll. Excludes time between polls, including waiting on SD or on a free PCM slot. WAV bypasses Core B. |
| 12 | Worst SD read time in µs | Longest successful removable-SD sector read initiated and completed by playback input, including FAT reads. Spans retries after pending status and the final sector copy. Cache hits, browsing, track admission, failed reads and internal storage are outside this sample. |
| 16 | Minimum ready audio in µs | Lowest sampled count of validated stereo frames in the software PCM ring and partial staging block after a PCM service step, divided by the output frame rate. Samples exclude prefill silence, pause and final EOF drain. Core B mailbox slots, published DMA banks and the hardware FIFO are outside this reserve. |
| 20 | Missed deadlines | Counts the terminal starvation, output underrun or DMA deadline fault seen while servicing PCM. A run stops on the first such fault, so the count is 0 or 1 once PCM service has begun. Silence-only service and unrelated faults are outside this count. |

The player starts a fresh profile on each native session, aggregates across
same-rate gapless successors, and retains samples after retirement until
the next session or media workspace reset. Live signal tools do not
sample these playback metrics. Reads do not clear the profile. Core B
publishes one atomic peak in its existing mailbox. Core A measures SD and
software reserve on the existing foreground path. The DMA IRQ publishes
its existing fault state. No buffer, linker reservation or IRQ handler
changes are required.

Timing samples use nominal 192 MHz CAL and 48 MHz system-core SysTick
counts, rounded down to whole microseconds. Each timed interval must fit
within one 24-bit period (about 87 ms for CAL and 350 ms for Core A).
The linked checks exercise simulated timing. Physical deadline margin
and stack high-water require a separate hardware run.

Build with `./scripts/player.sh build` and run these linked checks from
the repository root.

```sh
cargo test --offline --locked --release -p opendac-sim --test dual_core linked_player_profile -- --ignored
cargo test --offline --locked --release -p opendac-sim --test dual_core linked_wav_48k -- --ignored
```

The linked PRF1 tests cover idle sentinels, malformed payload rejection,
active FLAC, retained metrics after retirement, WAV without a CAL sample,
and exclusion of an injected DMA bus fault from the deadline count. The
linked memory check measured 4,640 bytes between low RX and the high page,
with the 5,224-frame software PCM reserve and 32-byte scratch guard
preserved.

The linked Core B mailbox test services input directly after parking Core A. Target compile-time layout assertions guard the PCM, input and flag offsets used by that test.
