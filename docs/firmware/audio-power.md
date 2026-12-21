# Offline audio power

[AudioPower](../../board/src/audio_power.rs) coordinates the existing [codec transcript](../hardware/codec.md#mock-boundary) and [I²S TX model](../hardware/i2s.md#model-contract). It uses caller-owned TX buffers and adds no PCM storage. The codec mock verifies ID, digital mute, 48 kHz format and powered-down readback. The TX model expands stereo PCM16 into two 32-bit slots, submits one 480-frame block at a time and has space for one pending block while a transfer is outstanding.

- **Start.** Supply a fresh codec transcript. Confirm muted setup, submit a zero block, then ask the output mock to confirm playback enable. The first producer refill can follow immediately. Resume retains the muted configuration and repeats zero priming.
- **Pause and standby.** Confirm mock mute before suppressing rearming. Drain the outstanding DMA block within its original timeout and discard unsent PCM. The caller owns the source position. Pause leaves the mock codec configured and stream clocks available. Standby additionally requires mock confirmation of codec standby and stream-clock release. A standby request during a pause drain promotes its destination. A shutdown coordinator can acknowledge audio quiescence only after observing `State::Standby`.
- **Fault.** Codec, output, DMA, producer, underrun and timing errors latch `Fault` and stop accepting work. The controller requests mute, halts outstanding DMA if TX is still active, and requests standby. Failed cleanup leaves the fault latched. A TX error already halts DMA inside `Tx`. A software underrun submits zeros through `Tx` before fault handling.

Feed `next_service_us()` into the event loop's earliest alarm independently of input, display and idle service. Pass monotonic microseconds that advance during sleep. Choose `Timing::new(poll_us, block_timeout_us)` with a positive poll interval at most one 10 ms block and a timeout at least one block. Poll deadlines can move forward while a transfer is pending. The block's absolute expiry stays fixed, including during drain. Completion at expiry is accepted. A late call faults before polling or rearming. Refill before the in-flight block completes.

The sequence is EchoLab mock policy. DMA completion confirms the modeled transfer only. FIFO drain, analog silence, valid clocks, safe gain, rail sequencing, power savings and recovery require separate verification. The output steps have no register implementation. The [hardware evidence and prerequisites](../hardware/audio-hardware.md#practical-acceptance-tests) still apply.

```sh
cargo test --offline --locked -p echolab-board --lib audio_power
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
cargo clippy --offline --locked -p echolab-board --lib --tests -- -D warnings
```
