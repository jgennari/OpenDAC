# Cortex-M3 native FLAC worker benchmark

The linked Thumb-2 image runs the board's `decode_core::Worker::poll` and `NativeFlac`. The benchmark verifies signed 24-bit stereo, left channel first, left-justified in 32-bit I²S words with zero low bytes. The comparison reads independent libFLAC PCM from the original recording and checks every emitted byte.

## Run offline

Use a saved worker ELF from the original experiment. The standalone worker is a retired build target.

**Historical benchmark, removed in v0.3.0.** The standalone worker benchmark used the local `thumbv7m-none-eabi` Rust target, the `flac` CLI and the retired Python/Unicorn tooling. The defaults used the original `target/hires/88200.flac` and `target/hires/96000.flac`; the measurements below are retained.


The historical script built the example with `live-flac`, release optimization level 3 and fat LTO. It uses `CARGO_TARGET_DIR=target/exp-worker-bench`, where it leaves `native_worker.map` and `thumbv7m-none-eabi/release/examples/native_worker`. Use `--elf PATH` to rerun without linking, `--blocks N` to change the four-block window length, or `--read-size BYTES` to change the 512-byte maximum read response. You can pass other fixed-block stereo 24-bit FLAC paths as positional arguments.

Unicorn loads the ELF segments, seeds MSP from the vector table and enters the real Core B reset trampoline in Thumb mode. The trampoline masks interrupts and passes the configuration pointer in R0. The example polls both mailbox endpoints in one emulated core. It uses the guest Rust client to service the worker's read requests and drain ready PCM. Host callbacks provide compressed bytes and compare borrowed PCM. Both sides still execute the library's release and acquire operations.

Each recording is indexed with libFLAC. The first window starts at the original file header and stops after the selected PCM prefix. The middle, largest-compressed-block and tail windows use the original compressed subframes. Their extraction rewrites the FLAC frame numbers, frame CRCs and STREAMINFO to create self-contained streams that the worker drains through `End`. The CLI compares all 24 source bits and checks the eight zero padding bits in each output word. The largest compressed block is a sampling heuristic. Other blocks could cost more to decode.

## Instruction counts

The run used Rust 1.96.0, Unicorn 2.1.4, pyelftools 0.32 and libFLAC 1.5.0. It also passed 127-byte read responses on the sampled 96 kHz recording. With a corrupted FLAC frame CRC the guest reported a decode fault before publishing PCM. Flipping one reference sample bit stopped the comparison at the first stereo frame.

The hook counts guest Thumb instructions and attributes the instructions from entry to return of each worker poll to the worker. Budget is 192 MHz divided by the source frame rate. A frame in this table contains two channel samples.

| Recording | Stereo frames checked | Worker instructions per frame, window averages | Peak block instructions per frame | Cycles available per stereo frame | Break-even cycles per worker instruction for peak block | Peak to first PCM at one cycle per instruction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 88.2 kHz | 73,685 | 151–353 | 410 | 2,177 | 5.31 | 9.66 ms |
| 96 kHz | 71,424 | 168–340 | 469 | 2,000 | 4.27 | 11.06 ms |

At one cycle per instruction the highest measured block costs 18.8% of the 88.2 kHz budget and 23.4% of the 96 kHz budget. That model is optimistic. The break-even column allocates the entire block interval to worker instructions. It excludes compressed input wait, producer backpressure, concurrent memory traffic, and Core A service time. Unicorn instruction counts do not measure branch or memory timing, hardware cycles, or whether 192 MHz is available to Core B. The longest observed individual poll was 4,299 instructions at 88.2 kHz and 4,849 at 96 kHz.

The decoder validates a complete FLAC block before publishing any of its PCM. The peak to first PCM is the worker instruction count from the prior block's last PCM transfer to the next block's first transfer, or from worker startup for the first block. At the optimistic one-cycle rate it already consumes about 852 and 1,062 frames of playback reserve. Doubling the assumed cycle cost would double those reserve requirements before storage delays. The integrated player allocates a separate 7,134-frame PCM reserve (74.3 ms at 96 kHz) and 2,048 bytes of compressed read-ahead. Usable headroom depends on prefill, DMA phase and outstanding slots. A favorable average decode rate can still leave the queue empty at a FLAC block boundary. [Pipeline buffering](../firmware/native-pipeline.md)

## Linked footprint and board handoff

| Item | Bytes |
| --- | ---: |
| Executable image span including vectors | 14,060 |
| Static writable span including alignment | 41,056 |
| Mailbox within writable span | 3,104 |
| Decoder workspace within writable span | 37,888 |
| Host configuration within writable span | 48 |
| Separate stack reservation | 8,192 |
| Stack span touched in sampled runs | 840 |

Unicorn zero-initializes the writable segment. The stack begins with a canary pattern and has an unmapped gap below it. The touched extent is the deepest overwritten canary and gives a lower bound on stack use for this guest, which runs both endpoints and keeps the decoder state on its stack. Production launch state, exception frames, and other player buffers need their own accounting. The linker addresses are synthetic emulator addresses.

In the integrated player, Core A parses STREAMINFO, owns the mailbox client, services source reads and feeds PCM to native DMA. CAL owns the decoder workspace and worker stack in HIGHRAM0. Since d7, the integrated player mirrors low RX from SYSRAM1 into HIGHRAM1 for CAL execution. The linked replay checks fetch locality. The emulator-only entry and host-call stubs above belong to the benchmark. [Core B interface](../firmware/decode-core.md) · [Board memory checks](../firmware/hardware-player-build.md)

## Comparison with physical timing

The d4 diagnostic reached about 20–21k accepted stereo frames/s at both rates before underflow. In the paired live d5 samples at Core A playing times 3,020 and 440,670 µs (`target/launch/d5series.log`), CAL elapsed grew by 327,159 units of 256 cycles. That implies about 191 MHz, consistent with the configured 192 MHz. Work accounted for 93.6% of the CAL elapsed delta, input wait 3.6% and PCM backpressure about 2.9%. Those builds fetched worker instructions from SYSRAM1 across the logic/high-domain bridge. The instruction hook cannot measure that path's timing. [CAL timing fields](../firmware/hardware-player-build.md#reading-native-status)

With CAL code mirrored into HIGHRAM1 and native SRAM response timing changed, d8 and f9 each completed all 16,416,000 frames at 96 kHz with zero underflows. At 88.2 kHz, d8 and f9 failed muted startup with zero source PCM because silent DMA completions arrived outside the cadence window. D10 completed 293,760 frames after its sweep, with sampled playback progression near 88.2 kframes/s. F11 completed all 14,985,173 frames at 88.2 kHz after programming the divider on the active fractional route. [Native trial results](native-trials.md#integrated-player)
