# v0.6.0 Settings playback continuity

The linked `settings_and_home_keep_music_running_until_explicit_return` replay
passed on the macOS `deb193c` ELF and failed on both `fee7ca3` ELFs. The
candidate running the timer editor fell behind on SD reads. The direct DMA
path had no PCM block ready at rollover, submitted silence, and entered fault
teardown. The test encountered the silent wire on its first slice after
queueing Back.

## Failure evidence

Temporary simulator tracing gave the same timeline on both candidate ELFs.
Cycles are at 48 MHz.

| Cycle | Observation |
| ---: | --- |
| 490,000,000 | Settings navigation starts. There have been 3,394 CMD17 reads. |
| 530,972,719 | `Player::service_capturing` calls `mute_output_fault` with error 23 already latched. [The direct renderer](../../board/src/bin/player/native/render.rs) returns 23 for `Progress::Underflow`, which means [DMA had no prepared block](../../board/src/i2s/dma.rs). |
| 532,000,000 | The test queues its first Settings Back, 21.4 ms after the fault. There have been 3,672 CMD17 reads and 938,252 I²S words. |
| 532,040,461 and 532,095,434 | The codec receives headphone stop (`0x080046 = 0x21`) and PCM mute (`0x090003 = 0xef`). |
| 534,000,000 | The failed slice contains 4,000 zero PCM samples while TX is active and DMA arms have advanced from 968 to 972. Host mute is false and the SD read count has stopped advancing. |

The 720,000-frame WAV lasts 15 seconds. At the failure boundary the wire had
carried at most 469,126 stereo frames, including startup silence. Fault
teardown explains the codec mute, and the fault precedes the Back input.
Instruction samples show the staged OLED transfer interleaved with native
audio service and SD polling. Over the first 875 ms of Settings navigation,
278 CMD17 reads could supply at most 35,584 stereo PCM16 frames against
42,000 required at the wire. The shortfall exceeds the 5,224-frame source
reserve. Over the same interval the passing macOS `deb193c` ELF issued 286
CMD17 reads and kept playing.

## Change

Give WAV reads up to 80 µs per foreground input visit, up from 40 µs. The
additional time lets more of the SD FIFO drain per visit between OLED bursts.
The existing 32-poll bound, service order, panel staging, and shorter
lower-rate compressed audio budget stay in place. The Settings test and the
USB Control code sharing from `4517f95` are unchanged.

## Reproduce and verify

From the feature worktree, run `./scripts/player.sh build` before and after
the fix. Save each ELF returned by `./scripts/player.sh path` before
rebuilding. The macOS baseline can also be built from an archive of
`deb193c` under `target/` with a separate `CARGO_TARGET_DIR`.

Both builds used Rust 1.96.0. The macOS build used Apple Clang 21.0.0 on
arm64. The Linux build used Ubuntu 24.04 amd64 with Clang 18.1.3 and
`AR_thumbv7m_none_eabi=llvm-ar`, with the workspace mounted at `/work`,
`CARGO_TARGET_DIR=/work/target/linux`, and the same player build script.
The macOS Virtual Nano replay executed both linked Cortex-M3 ELFs.

Set `NANO_RX` to each saved ELF and run the exact test on the baseline,
failing candidate and fixed builds.

```sh
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  settings_and_home_keep_music_running_until_explicit_return -- --ignored --exact --nocapture
```

Run the remaining checks on each fixed ELF. The FLAC navigation replay
requires `flac` on PATH.

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$NANO_RX"
node scripts/audit-player-panics.mjs "$NANO_RX"
./scripts/player-metrics.sh "$NANO_RX"
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  -- --ignored --nocapture settings_and_home_keep_music_running_until_explicit_return \
  player_control_latency flac_navigation_latency \
  play_tap_pauses_and_resumes_then_play_hold_stops_from_library \
  stereo_peaks_follow_source_and_clear_when_paused live_sine_frequency_refresh \
  usb_shutdown_near_eof_prevents_queue_advance
cargo test --offline --locked --release -p opendac-sim \
  --test dual_core --test audible --test lifecycle -- --ignored --nocapture \
  linked_wav_48k_matches_synthesized_pcm linked_mode2_wav_direct_playback_restart_and_guards \
  linked_player_profile_reports_live_and_retired_metrics linked_boot_proof_and_device_request_guards
```

| ELF | Low RX at `fee7ca3` | Low RX with fix | Margin above 4,096 B |
| --- | ---: | ---: | ---: |
| Apple Clang | 4,856 B | 4,844 B | 748 B |
| Linux Clang | 4,204 B | 4,192 B | 96 B |

Both fixed ELFs pass the memory and panic audits. The IRQ pause, Back, and
same-boot restart replay measured Core A MSP and PSP peaks of 112/4,096 B
and 6,520/8,192 B on both ELFs. All seven selected endurance cases passed on
both. The four WAV, profile, and boot/request guard replays also passed on
both. The FLAC rocker published in 213.00 ms while playing and 198.75 ms
while paused, with zero faults or underruns. The playback control replay
reported 50 ms pause and 60 ms resume.

This is linked simulator evidence for digital playback, controls, and
resource budgets. Physical SD timing, input, and analog output remain
unmeasured. The verification used targeted replays without a full suite or
distribution build.
