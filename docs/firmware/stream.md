# Polled PCM stream

The board stream accepts an `opendac::signal::Signal` and generates signed
16-bit stereo PCM at 48 kHz without heap allocation. Sine, square, triangle,
saw and the four channel checks sustain until stopped. The oscillator phase
and channel mapping carry across service calls and one-second generator
rollovers. White, pink and brown noise play for two seconds, and linear and
logarithmic sweeps play for ten seconds. A new take starts with the shared
generator's 10 ms fade-in. Stop requests fade over up to 480 generated
frames. A finite take already in its natural end fade completes that fade.
Digital gain matches the board PCM pipeline at one eighth of the generator's
output.

`Pcm` can render a frame at a time or fill a caller-owned slice and pad its
unused tail with zeros. `Stream<F>` owns an implementation of the `Fifo`
trait and manages a single selected signal. The adapter supplies exclusive
access to an already configured 48 kHz transmitter with a halted, empty
32-word FIFO and a clear underrun flag. Each pair is written left first in
two 32-bit words, with PCM in the upper 16 bits.

1. Call `start(signal)`, then call `service(budget)` until it primes the
   FIFO with 16 silent pairs and starts the transmitter.
2. Keep calling `service` while running. Each call takes one FIFO snapshot
   and writes at most the caller's budget, four complete frames, and the
   number of pairs that fit in the reported free words. Zero budget still
   checks status. Full FIFO backpressure preserves the PCM position.
3. Call `stop()` and keep servicing until `Stopped`. After the fade or a
   natural end, the stream queues 16 silent pairs, then waits until at most
   ten silent words remain before halting. This leaves headroom for one
   four-frame service interval before the FIFO empties. A request during
   priming cancels immediately.
4. A latched underrun, an empty FIFO during playback, an invalid level, or
   an adapter error latches a fault and attempts to halt and discard queued
   audio. Call `abort()` to acknowledge a fault and return to `Stopped`
   once halt succeeds. Use the same method to cancel a stalled drain.

## Music PCM16 output

`stream::music::Output<F>` accepts 48 kHz stereo PCM16 from a foreground
producer and owns the same `Fifo` interface as the signal stream. The caller
supplies two 128-frame blocks (`music::Blocks`, 1,024 bytes total) in exclusive
RAM for the lifetime of the output. A `write_block()` loan gives the producer one
free block, and `publish(count, last)` makes just its valid prefix readable.
Drop the loan on a pending read. On a read error, drop it and abort the output.
The last block may be empty. A published block stays unavailable to the
producer until its last frame has been written to TX or the queue is flushed.
The CPU writes every FIFO word. The adapter uses no DMA.

1. Give the adapter a halted, empty FIFO, set the target using
   `set_volume(ui.music_volume())`, and prefill both blocks when available.
   Pass raw PCM to the loan from a bounded decoder call. The current
   `Player::refill` already applies gain. Menu wiring needs a raw refill entry
   point so this adapter owns the music gain. Preserve the existing scaled
   entry point for its callers.
2. Call `start()` after publishing data or EOF, then poll
   `service(MAX_SERVICE_FRAMES)`. TX starts after 16 silent pairs. While TX is
   active, service it at least every 80 µs with the full budget and service it
   before taking on more UI, Live, display or storage work. Refill a free
   block as soon as possible. A software queue miss before EOF faults rather
   than treating a pending read as the end of a track. Two blocks hold up to
   5.33 ms of source audio. The hardware FIFO holds about 333 µs and still
   needs service while both blocks are full. A synchronous SD call can miss
   the TX deadline regardless of the number of published blocks.
3. Update volume on input and use `set_paused` for pause and resume. While
   paused, the output preserves unread PCM and clocks silence after a short
   release from the last sample written. Keep polling during pause. The
   10 ms gain ramp starts from the current gain after a volume adjustment and
   starts from zero on resume or a new track. Music defaults to 15 percent
   and accepts 0–100 percent of a digital ceiling of one quarter of signed
   32-bit slot full scale. This matches the production Bench slot scaling.
   Bench level is independent. Audio already in the hardware FIFO retains
   the gain in effect when it was written.
4. After the last PCM, the output releases the final sample over at most 64
   frames, writes 16 silent pairs and halts once the queued PCM is known to
   have drained. Only call `Player::finish` when `finished()` is true, then
   call `abort()` to reset the output for the next track. Flush with
   `abort()` on Stop, replacement, removal, remount, decode failure or Loader
   entry. Any FIFO error or starvation discards software PCM, latches Fault
   and attempts hardware halt. Keep the FIFO and backing RAM reserved until
   `abort()` confirms halt. Resolve a cleanup failure before rearming TX,
   repurposing scratch or handing control to Loader.

The installed Home menu's Bench path calls `ack::play_tool` from
`LiveMenu::run_tool`. The guarded `route::with_tx` primes and starts TX before
the codec callback, and `route::tool_burst` writes into that active FIFO. The
codec keeps TX clocked through remute and shutdown. For a muted Music
integration, split route setup at the configured, cleared, halted FIFO
boundary and hand TX to `Output<I2s1<…>>` there. Keep manual mute and headphone
power-down asserted. Reserve polled TX for only one owner, and restore the
guarded clock and pad setup after confirmed halt. The current active Bench
callback has a different TX lifecycle, and the music adapter's automatic
halt is only for the muted route. Any later audible route needs to preserve
clocked remute and codec teardown. Run the adapter's mock FIFO tests with
`cargo test --offline --locked -p opendac-board --lib stream::music::`.
The tests cover buffer reuse, EOF, pause, gain, starvation and halt recovery.
Nano timing and electrical qualification remain open.

## I²S1 hardware adapter

Firmware supplies ordered 32-bit register access through the existing
`Registers` trait, re-exported by `stream::hardware`. Before attachment,
configure the I²S1 clock and pad route, assert codec manual mute, and power
down the headphone amplifier. Keep codec mute and amplifier power-down
asserted throughout playback. The adapter requires exclusive access to a
clocked, halted, empty I²S1 with TXCR `0x401f`, CKR `0x0003_3f3f`, TX
underrun clear, and DMA and FIFO interrupts disabled. This is the 32-bit
stereo layout from the muted proof. See [I²S evidence and timing](../hardware/i2s.md).

```rust,ignore
use opendac_board::stream::{MAX_SERVICE_FRAMES, control::Playback, hardware::I2s1};

let fifo = I2s1::attach(&mut registers, || monotonic_us())?;
let mut playback = Playback::new(fifo);
// In the cooperative loop, route input and then poll on the I²S deadline.
playback.service(MAX_SERVICE_FRAMES)?;
```

Use `Stream::new(fifo)` instead when the caller selects signals directly.
The clock returns monotonic microseconds as a wrapping `u32`. Poll with the
full frame budget every `SERVICE_INTERVAL_US` (80 µs) or sooner, including
through graceful stop. A full FIFO holds about 333 µs of stereo. Schedule
UI, display and other work in slices that leave time for the next poll.
The adapter faults on `STALL_TIMEOUT_US` (334 µs) without observed FIFO
consumption. A graceful stop has `STOP_TIMEOUT_US` (12 ms) from the first
request, or from the start of the silent tail on natural completion. A
repeated stop request preserves the original deadline.

On stop or fault, the adapter stops TX, clears the TX FIFO and acknowledges
the underrun latch. FIFO clear verification is capped at 32 checks per halt
attempt. If cleanup fails, the stream reports the failure and `abort()`
retries it. Call `stop()` and service through `Stopped`, or call `abort()`
and check its result before releasing the adapter. Drop attempts cleanup
as a fallback. The caller owns restoration of the clock and pad setup after
releasing the adapter.

## UI playback control

`opendac_board::stream::control::Playback<F>` owns a `Stream<F>`. Keep one
`Ui` and pass events from physical controls and valid input events from
`opendac::device_protocol::serve` to `playback.input(&mut ui, event)`. The adapter
applies the shared home-screen rocker mapping and consumes Play in the same
call. The caller supplies the display snapshot to `serve` and handles its
reply, rendering, status flags and non-audio UI requests.

Play toggles the selected test signal. Navigation stops playback, while
Export and zero detents leave it alone. Pitch changes on tuning inputs
replace an active sine, square, triangle or saw with the same waveform at
the new frequency. The board fades and drains the old take before priming
the new one, so a retune restarts oscillator phase. Repeated tuning updates
the one pending replacement. Stop, navigation, screen sleep and faults
discard pending playback. Use `playback.tick(&mut ui, elapsed_ms)` for the
UI timers so that sleeping stops audio and the first input only wakes the
display.

Call `playback.service(budget)` regularly, including while a take is fading
or draining. It arms pending playback when the stream is stopped and calls
the bounded FIFO service once. Use `stop()` for a graceful stop and
`abort()` to halt immediately or recover from a fault. After recovery,
playback requires a fresh Play event.

## Muted RX proof

With `live-stream`, the existing muted RX proof uses `Pcm` for 4,800 stereo
frames of 1 kHz sine. It requests stop after frame 4,320 (90 ms), supplies
the 480-frame stop fade, and then queues 16 silent pairs. The route multiplies
each signed PCM16 sample by 512 before casting to a FIFO word, preserving
detail below the upper 16 bits. Peak signed word magnitude is 209,408.
The route checks active FIFO status on each poll, writes at most four pairs,
delays once per poll, and caps the burst at 40,960 polls. The existing route
owns all transmitter setup and cleanup.

Run the host tests offline with
`cargo test --offline --locked -p opendac-board --lib stream::`.
They cover sustained sine phase and samples across four seconds of simulated
FIFO playback, stereo routing, fade and stop behavior, FIFO budgets, fault
recovery, and the muted burst envelope and slot scaling. Fake I²S registers
exercise the real register sequence, sustained playback at 80 µs cadence,
deadline wraparound, and cleanup retries. The playback control
test sends encoded USB Live requests through `serve` and the shared UI,
compares over two seconds of sustained sine against reference PCM at the
FIFO, applies a physical frequency change, and sends USB Play again to
stop and drain.

## Live sustain test

The [bench commands](../history/pinned-deploy.md#usb-controlled-muted-run) use the existing receiver proof route. The menu allows a new Start after a clean startup or completed run. It acknowledges the command before synchronous codec setup, then queues a 1 kHz stereo sine through I²S1. The receiver must start in its expected reset state or the exact muted state left by the previous pass. No path clears the PCM mute bits or powers up the headphone stage.

During the burst the foreground loop refills the FIFO and services USB after approximately eight new frames. It advances SysTick time while deferring ADC scans, physical controls and redraws. Stop shortens the remaining run to a fade and the same silent FIFO tail. A pending Loader request also ends the burst before the outer loop can reset. On return the routine reports status from before TX, startup, steady transmission and shutdown. Frame counts track queued audio frames and exclude the silent tail. This test does not establish wall-clock accuracy, analog output quality or gapless concurrent rendering.

## Phase 4 buffered qualification

The [muted 64 KiB profile](../history/pinned-deploy.md#buffered-qualification) uses the existing receiver setup and teardown, boot proof and three-second Live command. It has no amplifier command. It requires the high page and scratch proof, a successful muted startup and configured USB. The older diagnostics and the explicitly armed the former editor remain separate profiles.

The [linker](../../board/player.ld) names two 1,024-byte blocks in the first 2 KiB of the tested scratch window, starting at `0x03004000` and `0x03004400`. Boot writes, verifies and clears the whole 16 KiB. Only the foreground playback entry takes the exclusive borrow. The queue (historical source: `../../board/src/stream/dma/polled.rs`) takes a producer closure returning signed 32-bit stereo pairs. It publishes a full block or the valid prefix at EOF. The reader releases each slot after its last pair. A partial refill cannot be consumed or overwrite a published block. File and USB sources should feed this same queue from bounded, already available data. An empty live source needs an explicit starvation policy because returning `None` signals permanent EOF.

The adapter (historical source: `../../board/src/bin/hello/ack/buffered.rs`) primes both blocks from the shared Pcm generator before TX, then renders at most four frames per slice. TX still polls the hardware and writes up to four complete pairs per FIFO sample. Stop applies the reference 480-frame fade at dequeue, including across block boundaries, without extending the 144,000-frame ceiling. The final block can contain an unused suffix. Sixteen silent pairs precede the final receiver sample. USB deconfiguration and Loader also request the fade. Hardware empty or TXUI returns 35 and an unpublished slot returns 52. Both abort the run through existing TX and receiver cleanup. A fault blocks new starts until reboot.

The input callback services EP0, reads GPIO2 for the digital controls and sends at most one OLED byte from a frozen mirror per call. A responding panel receives one complete rotated refresh. A startup NACK suppresses further panel traffic. The callback leaves full rendering and rocker ADC sampling until after TX. The offline replay (historical script, removed in v0.3.0) checks both block ranges, stereo words, simulated GPIO wheel, Live wheel, Select, Back and framebuffer reads, a 556-byte OLED refresh with ACK, a headless early Stop with NACK, cleanup and Loader. Its simulated ticks and FIFO consumption are synthetic.

### Reading BUF1

Send a standard Live request with opcode `0x0d` and zero payload. The `0x8d` reply echoes the sequence and contains ASCII `BUF1` then 14 little-endian u32 values in the order below. Read after terminal status. The report is cleared during a new run.

| Index | Field |
| --- | --- |
| 0–1 | Stereo frames queued excluding tail, blocks published including two primed |
| 2–3 | Maximum rendering slice ticks and maximum elapsed ticks from first render slice to publication of a replenished block, including intervening work |
| 4–6 | Minimum valid sampled FIFO words, terminal FIFO error 35 indicator, queue starvation count |
| 7 | Ticks from observing Stop at callback return to writing the final silent pair, zero for natural completion |
| 8 | Boot-to-cleanup stack watermark in bytes, estimated by scanning the reset pattern in four-byte units |
| 9–11 | Live callback count, accepted Live inputs during the run, ACKed OLED bytes |
| 12–13 | Maximum ticks between successful FIFO service entries, nominal SysTick Hz |

SysTick runs down modulo 2²⁴. The intervals assume less than one wrap at the nominal 48 MHz. The FIFO minimum and gap exclude failed polls. The Stop interval excludes host delivery, final serialization and receiver cleanup. Host Stop-to-terminal includes USB and status polling. Neither measures jack silence. A 128-frame refill has 128,000 nominal ticks. The FIFO holds at most 16 stereo frames. See the [DMA audit](../hardware/dma-audit.md) for the separate DMA ownership and timing gates.

### Nano digital measurements

**HW 1.0.0, 2026-12-17.** First candidate `e854184c124629a03c5294bd9d462631c22ccba9d00704bf89627903554d0c57` used size optimization and up to 12 receive entries per USB poll. The early Stop completed at 18,947 frames. The full run failed at 48,076 with error 35 and zero software misses. The maximum refill spanned 129,839 ticks. The fault occurred near the first oscillator rollover, where Pcm briefly advances two generators. Its cause was not isolated. Live still returned to Loader. See `target/deploy/slots-ehrjjxcp/load1.log`.

**Revised candidate** `a5041ce9ba0f528990bf722f9b6f1eb0570ce407496fe89c046b600d7b4c1f8e` uses release optimization level 3 with LTO and handles at most one USB RX status entry per poll. Both changes apply only to the muted buffered build. The lower RX segment ends at `0x0305e108`, leaving 3,832 bytes before the retained high page. The offline run checked 6,833 frames with early Stop and 144,000 with the simulated panel. The damaged-page replay rejected Start without touching scratch.

The Nano returned DAC ID `43 13 10`, all three RX64 proof values and startup checksum `29c66f8a`. Across three pairs of runs, every terminal state was Complete with error zero, receiver bytes `00 00 00 00` and zero FIFO or software underruns. Each full run published 1,125 blocks. Each early Stop ended exactly 480 frames after acknowledgement. The load loop interleaved a wheel detent, Select, Back, inverse detent and a full 512-byte mirror read. GPIO sampling stayed enabled. The Nano had no responding OLED and sent zero active panel bytes. No physical wheel gesture was required.

| Run | Frames | Inputs / mirrors | Max slice ticks | Max refill ticks | Min words | Max service gap ticks | Stop ticks | Host Stop to terminal |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 early | 16,403 | 4 / 1 | 1,337 | 77,455 | 11 | 9,898 | 493,811 | 55.02 ms |
| 1 full | 144,000 | 64 / 16 | 2,355 | 108,709 | 9 | 10,820 | 0 | — |
| 2 early | 19,575 | 8 / 2 | 1,337 | 77,291 | 11 | 9,906 | 493,337 | 56.96 ms |
| 2 full | 144,000 | 60 / 15 | 2,355 | 101,973 | 11 | 9,906 | 0 | — |
| 3 early | 20,578 | 8 / 2 | 1,337 | 77,289 | 11 | 9,906 | 493,945 | 52.30 ms |
| 3 full | 144,000 | 64 / 16 | 2,355 | 99,449 | 11 | 9,898 | 0 | — |

At nominal clock the worst refill took 2.265 ms of 2.667 ms, with 402 µs left from first slice to the nominal block deadline. Longest slice was 49.1 µs and longest service gap 225.4 µs. Nine sampled words represent four whole stereo pairs plus one word. These extrema need not coincide. Stop to final queued silence took 10.28–10.29 ms. The boot-inclusive stack watermark was 3,292 of 4,096 bytes on every run. These observations cover this workload and clock assumption only. The full primary readback matched the revised candidate and both secondary reads matched stock. The local ELF, candidate, readbacks, health and load logs are in `target/deploy/slots-aajdzzz1/`.

**Scope of result.** This qualifies the bounded, headless, polled sine test under the measured load. The shared queue has host coverage with the Bench renderer. Bench on-device output still uses its existing direct polled path. Active OLED timing, physical key latency, worst-case synthesis, storage stalls, DMA, uninterrupted playback and analog performance remain open. No output was armed or measured.

**Return to the editor.** The buffered image acknowledged Loader. The previously installed bench ELF and candidate were reverified and restored through the primary-only pipeline. Full primary SHA-256 returned to `4ffd8f9e1f1f5b770331753c9c5b3c49dc433435bcb5e51ec4b91bee747485a7`. The secondary retained `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`. Live reported the expected DAC ID and RX64 values. Wheel +1 and −1 returned mirror checksums `994e8564 → 7253a8ac → 994e8564`. The final status was Idle at run 0 with zero frames, faults, cleanup and underruns. See `target/deploy/slots-f1kc1bbp/`. This was the saved editor binary, not a new installation of the refactored Bench source. The rebuilt 32 and 64 KiB Bench variants passed offline replay with observed stack watermarks of 3,656 and 3,696 bytes respectively.

### Muted Bench waveform matrix

**HW 1.0.0, 2026-12-17.** The [matrix diagnostic](../history/pinned-deploy.md#muted-bench-waveform-matrix) uses the shared Bench renderer (historical source: `../../src/diagnostics/render.rs`) and the same two scratch blocks, polled FIFO and guarded receiver path as the sine trial. It keeps headphone power down and PCM muted. It preserves the renderer's natural case envelopes. Early Stop scales the next 480 pairs by (479 − index) / 480 with signed truncation, then queues 16 silent pairs. Both plans finish in a partial block. EOF publishes the valid prefix even if the last render slice exactly consumed its budget.

| Plan (historical source: `../../src/diagnostics/matrix.rs`) | Sequence | Frames / blocks | Full word hash |
| --- | --- | ---: | --- |
| 1 | Six 251 ms cases separated by 1 ms gaps. Stereo 1 kHz sine, inverted-right 19,999 Hz square, left triangle, right saw, silence and inverted-right 20 Hz sine | 72,528 / 567 | `f51cd400` |
| 2 | Five contiguous 300 ms cases. Stereo log sweep, inverted-right pink noise, left linear sweep, right white noise and stereo brown noise | 72,000 / 563 | `4ecc2afe` |

Live opcode `0x0e` accepts a single selector byte and zero padding. Zero queries the current selection. Values 1 and 2 select while Idle or Complete. Selection alone never starts playback. The `0x8e` payload contains `MAT1` and three little-endian u32 fields for selected ID, plan length in frames and output hash. Read the hash after completion. The firmware starts at `0x811c9dc5`, XORs each 32-bit left then right word and multiplies by `0x01000193` modulo 2³² per word. It includes planned silence and the Stop fade and excludes the tail. This is a check of the words submitted to TX. No external serial capture or analog measurement was made.

**Offline.** Thumb replay compared every stereo word against the native fixture for both full plans with simulated OLED ACK and both early Stops with NACK. It also checked GPIO wheel sampling, Live input, malformed selection, active selection rejection, receiver cleanup and Loader. The original buffered sine replay passed separately. The matrix lower segment ended at `0x0305e9d8`, leaving 1,576 bytes before the retained proof page.

**Nano digital.** The primary readback matched `323a922cbdd6eff475698f08f111305794b584ffacf0daf709081d2ebd74d737`. During reboot the installer rejected an unexpected USB identity after verifying both slots. A separate check confirmed a new Live identity on the original port, DAC ID `43 13 10`, startup checksum `29c66f8a`, flags zero and all three RX64 values before Start. Each of three passes ran both plans to early Stop and natural completion. All 12 returned Complete, error zero, receiver flags all clear, no FIFO or queue underruns and the expected word hash. The test queued 553,905 frames with 200 Live inputs and 50 full mirror reads. The physical OLED was unavailable. No physical gestures were made.

| Plan and outcome | Max refill ticks across three runs | Minimum sampled words | Stop acknowledgement frames in run order |
| --- | ---: | ---: | --- |
| 1 early | 112,469 | 12 | 19,619 / 19,135 / 19,279 |
| 1 full | 57,535 | 12 | — |
| 2 early | 99,883 | 12 | 18,937 / 20,475 / 19,996 |
| 2 full | 57,027 | 12 | — |

At nominal 48 MHz the longest refill was 2.343 ms, leaving 324 µs against the 2.667 ms period from the first slice. The maximum slice was 1,109 ticks (23.1 µs), and the longest sampled service gap was 9,458 ticks (197.0 µs). Stack watermark was 3,292/4,096 bytes throughout. Each early Stop added exactly 480 frames. Firmware Stop to final queued silence took 493,735–494,129 ticks (10.286–10.294 ms). Host Stop to terminal took 44.25–63.14 ms. These are observed extrema for these fixed plans and USB workload. The measurement endpoints and sampling limits are described under [BUF1](#reading-buf1). See `target/deploy/slots-jibssnvl/` for the ELF, candidate, installation log, readbacks, health, replays and three load logs.

**Recovery.** Software Loader returned from the matrix image. Full readback after restoration matched the saved editor primary `4ffd8f9e1f1f5b770331753c9c5b3c49dc433435bcb5e51ec4b91bee747485a7` and the unchanged stock secondary. RX64 passed and Live wheel checks returned the 1 kHz editor to its original checksum. Final status was idle, run 0 with no faults or underruns. Logs and readbacks are in `target/deploy/slots-kpitpy7y/`. Analog output remained disarmed throughout.

### Muted live edits and pause

The editable source (historical source: `../../src/diagnostics/transition.rs`) starts with the two-second reference case. The same scratch queue and polled TX retire already rendered pairs, including the partial producer block. An accepted action affects the first unrendered pair, up to 256 frames ahead of the TX count. A running edit fades down over 128 frames, changes the periodic oscillator at zero gain without resetting phase, then fades up over 128 frames. Pause fades down and freezes phase and envelope while the queue continues to supply zeros. A paused edit takes effect silently. Resume fades up. Paused frames count toward the fixed 96,000-frame deadline. The sink scales the final 480 pairs on completion or early Stop using the matrix Stop rule, then queues the same silent tail. Stop caps the producer too, so terminal silence excludes any unused suffix.

Live opcode 15 (historical source: `../../src/diagnostics/edit_wire.rs`) accepts a zero-padded payload. Byte 0 selects query (0), edit (1), pause (2) or resume (3). Edit adds wave (1 sine, 2 square, 3 triangle, 4 saw), route (0 stereo, 1 left, 2 right, 3 inverted right), attenuation in dB and little-endian u16 Hz. Invalid packets return a protocol error. The 0x8f payload is `EDT1` followed by six little-endian u32 values. They give acceptance, output count, producer count, producer mode (0 running, 1 fading down, 2 paused, 3 fading up), fully paused frame count and terminal word hash using the MAT1 convention. Positions and mode precede the command. Query succeeds without changing playback. A valid action returns acceptance zero outside active playback, during a fade, in the wrong mode or without space for the transition.

**Offline, 2026-12-17.** The Thumb replay (historical source: `../../board/hello/live_edit_verify.py`) compared every TX pair against the native fixture at the command positions reported by the producer. Simulated OLED ACK passed 96,000 frames. NACK passed Stop while paused at 9,513 frames and Stop after resume at 10,649. Cleanup, rejected commands and Loader return passed. The diagnostic's lower segment ended at `0x0305eb20`, leaving 1,248 bytes before the proof page.

**Nano digital, HW 1.0.0.** The [muted edit profile](../history/pinned-deploy.md#muted-live-edits-and-pause) matched primary readback `776af75cbd583a75237ccf17105dda4a883263b6b304a9287c640e130b0d51b6`. A server restart interrupted the first host log. The Nano returned Complete at 96,000 frames with error zero. Exclude that incomplete log from the following results. Three fresh passes changed frequency, route, attenuation and waveform, paused, edited while paused and either resumed or stopped. Live issued 116 input events and read 29 full mirrors across 479,744 frames. The physical OLED was unavailable and the test used USB input. No analog measurement was made.

| Pass | Resume to 96,000 frames, hash | Stop while paused, frames / hash | Max refill ticks | Minimum sampled FIFO words |
| --- | --- | --- | ---: | ---: |
| 1 | `92a5f3f9` | 59,622 / `f343581a` | 102,714 | 12 |
| 2 | `dc98a530` | 72,156 / `265818d9` | 105,948 | 12 |
| 3 | `25c034bd` | 59,966 / `0ac6537e` | 104,203 | 12 |

All six hashes and paused counts matched host replay at the observed command positions. Producer lead reached 217 frames and ended at zero each time. All runs returned Complete with clear receiver flags and zero FIFO or queue underruns. At nominal 48 MHz the longest refill took 2.207 ms, leaving 459 µs against the 128-frame period. Maximum slice was 1,462 ticks (30.5 µs), maximum sampled service gap 9,748 ticks (203.1 µs) and stack watermark 3,316/4,096 bytes. Each Stop added 480 frames. Stop to final queued silence took 493,256–493,802 ticks (10.276–10.288 ms), with host Stop to terminal 54.93–74.48 ms. See `target/deploy/slots-molztiw_/load2.log` through `load4.log` and the adjacent readbacks and replay logs.

**Recovery.** Loader returned from the diagnostic. Both full readbacks matched the saved editor primary `4ffd8f9e1f1f5b770331753c9c5b3c49dc433435bcb5e51ec4b91bee747485a7` and unchanged stock secondary. During reboot the installer rejected an unexpected USB identity after verifying the slots. Without another write, an independent check confirmed a new stable Live identity on the same port, DAC ID `43 13 10`, flags zero and all RX64 fields. Wheel +1 and −1 returned `994e8564 → 7253a8ac → 994e8564`. Final status was idle at run 0 with zero faults, frames and underruns. See `target/deploy/slots-tdtmma2u/`.
