# Checked native FLAC session

[`native_session::Session`](../../board/src/native_session.rs) is an opt-in Core A
orchestrator for an isolated digital trial of stereo PCM24 at 44.1, 48, 88.2 or 96 kHz.
The shipped Live Player retains its existing playback path. The session
keeps the headphone stage down, the PCM path manually muted, and analog
output isolated for the entire trial.

## Integration

1. A board backend implements `native_session::Board` and exclusively
   reserves the clock, I²S1, DMAC1, codec, CAL-core boot and runtime SRAM,
   and storage boundaries. Construct the clock controller from the verified
   Loader handoff. Pass the same file's parsed `StreamInfo` and byte length to
   `Session::start`. The session checks the selected parent, backend
   qualification, audio/storage/worker/clock boundary, and the read-only
   `core_start::Handoff` before its first configuration write. [CAL worker](decode-core.md)
2. The session selects the APLL profile and configures the stopped I²S1
   route. For a qualified boosted backend, use `Format::configure_i2s_for_rate`
   with `Rate::Playback` in `Board::configure_boosted_i2s`. The route divides
   the 48 MHz Loader APLL by one or the 192 MHz playback APLL by four,
   giving the fractional divider 48 MHz for each native sample rate.
   Use `ClockRestore::restore` in `Board::restore_boosted_i2s` under the
   same APLL profile. The backend prepares the CS43131 through the
   verified crystal-ready and direct-clock checks at power byte `0xf6`.
   The session programs and reads back the native codec format while muted.
   The existing 48 kHz receiver prepare routine continues past this insertion
   point and powers the ASP, so it cannot serve directly as the preparation
   hook. [Native codec](native-codec.md) · [Playback clocks](playback-clocks.md)
3. In `arm_track`, use `prepare_worker` to bind the file size, mailbox and
   native decoder workspace. Launch Core B with the worker and decoder,
   and use `attach_track` to attach the selected DMA rate and arm the
   corresponding `native_pipeline::Track`. The backend owns the launch and
   retirement confirmation, including partial startup. Run `Session::poll`
   within the qualified FIFO budget. Schedule `poll_input` separately.
   For the native SD backend, use `native_pipeline::poll_sd_file` in the
   read callback to advance one bounded SD step and return zero while
   pending. When input polling ends, explicitly shut down the streaming
   card to discard any pending CMD17 before declaring storage idle.
   [Pipeline](native-pipeline.md) · [SD scheduling](sd-rearm.md)
4. On EOF the track drains. On Stop or a track fault it aborts DMA and
   requests worker cancellation. Once `Track::halted_outcome` confirms DMA
   and TX are idle, the session releases the transport and enters
   `Cleaning`, even if Core B's mailbox remains nonterminal. The next
   `Session::poll` calls `Board::retire_track`. Keep polling after a failed
   admitted start, too, and retain the `StartError` for diagnostics. [Stop sequence](player-stop.md)
5. Implement retirement as bounded steps. For partial startup, establish
   transport idle first. Any wait for a cooperative worker must have a
   deadline. Use a qualified park or reset path independent of mailbox
   acknowledgement and verify that Core B can no longer access its arena
   or stack before returning success. Verify pads disconnected as part of
   this step. If the backend cannot confirm retirement by its deadline,
   return an error and retain the reservation. The session reports
   `Progress::CleanupFault` with `CleanupError::RetireTrack` and preserves
   the original track outcome.
6. After retirement, the session recovers the codec, checks a fresh quiet
   boundary, restores the I²S route, and verifies idle clocks. Both
   `HaltFault` and `CleanupFault` block new starts. Retry only after
   rechecking the failed step. An unconfirmed PLL or lost route snapshot
   requires separately qualified recovery.
7. Dropping an incomplete session publishes mailbox cancellation when a
   track is present and invokes `Board::quarantine`. Both operations are
   software-only. The session suppresses the quarantined resource
   destructors, including the DMA playback destructor. The backend latch
   must prevent every other owner from reusing the hardware and SRAM.
   Cleanup occurs through explicit polling while the session is retained,
   or through separately qualified board recovery after quarantine.

## Remaining work on Nano

- **Core B.** Run the CALB marker probe on the exact Loader handoff first.
  Establish reset release and reassertion, bridge and SRAM visibility, and
  loader return. Link and reserve a worker stack, context, mailbox and decoder
  workspace. Supply the worker entry and confirm physical retirement,
  including fault or timeout, before reclaiming SRAM. The marker probe
  exercises a distinct launch context from live decoding. [CAL marker probe](../verification/core-qualification.md) · [Core B bring-up](decode-core.md)
- **Clock and route.** Qualify the 192 MHz profile and the rate-aware I²S
  route on Nano. Verify both APLL transitions, dependent clocks and
  watchdog/SysTick time accounting. Measure 64 clocks per frame, LRCK at
  44.1, 48, 88.2 and 96 kHz, and BCLK at 2.8224, 3.072, 5.6448 and 6.144 MHz
  respectively, including
  fractional clock quality and two 32-bit slots. [Playback clocks](playback-clocks.md)
- **DMA and scheduling.** Confirm exclusive DMAC1/request 2 ownership
  and linker-reserved coherent SYSRAM0 DMA buffers. Pass the guarded memory
  visibility and muted request-paced TX tests before streaming. Measure
  end-to-end decode gaps, SD reads and DMA rearm margin on both original
  recordings during UI, USB and OLED service. The older resampling player
  starved on those recordings. Host decode and DMA models cannot establish
  the physical deadline margins. [DMA gates](../hardware/dma-audit.md#verification-gates) · [Recording history](../history/large-card.md)
- **Receiver and output.** Supply the board's verified isolation, pad and
  receiver preparation/recovery backend. Capture serial channel order and
  sample alignment at both rates. An audible firmware path additionally
  needs native-rate ASP/HP power-up, gain and mute checks, and continuous
  valid clocks through confirmed codec shutdown before transport teardown.
  Verify output level, EOF, manual Stop, interruption and Loader return on
  the board. [Native codec](native-codec.md) · [Stop evidence](player-stop.md)

The session tests run the real clock controller and native codec/I²S helpers
over register models for both formats, including boosted route rollback
and restore ordering. A real pipeline track with an unserviced mailbox
exercises retirement independently of worker acknowledgement. Scripted
faults cover pending DMA halt, retirement failure and retry, and active
or partial-start quarantine without destructive drop. The optional
recording test uses the real STREAMINFO and file sizes. The companion
pipeline tests exercise decoder and modeled DMA against the recordings'
complete PCM. ARM library compilation checks
`no_std` integration. The session has no verified on-device backend yet.

```sh
export CARGO_TARGET_DIR=target/exp-session-retire
cargo test --offline --locked -p echolab-board --test native_session -- --include-ignored
cargo check --offline --locked -p echolab-board --lib --features live-player --target thumbv7m-none-eabi
```
