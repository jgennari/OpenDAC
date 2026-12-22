# Live Signal Tools on Virtual Nano

From the repository root, build the linked IRQ player and run the release-mode simulator tests.

```sh
./scripts/player.sh virtual build
cargo test --offline --locked --release -p opendac-sim \
  --test lifecycle --test audible -- --ignored
```

The harness uses the default Virtual Nano ELF. Set `NANO_RX` to the absolute path to a specific linked ELF to verify that image. The focused checks run with the same ELF and require no attached player, sound device, media encoder, or external recordings.

```sh
cargo test --offline --locked --release -p opendac-sim \
  --test lifecycle linked_live_ -- --ignored
cargo test --offline --locked --release -p opendac-sim \
  --test lifecycle linked_tools_timed_stop_restart_and_fault_lockout -- --ignored
cargo test --offline --locked --release -p opendac-sim \
  --test audible linked_music_tools_music_transition -- --ignored
```

- Start from the Tools list over USB control and check that Play opens the live editor. Compare signed I²S PCM with guest clock cycles at 48 kHz. The tone runs beyond two seconds with continuous output. Select changes tuning, rotation retunes without an audible gap, and Previous and Next write codec attenuation within the configured volume limit.
- Pause and edit while paused, then resume at the new pitch. Back must mute and retire output. The codec transcript records the timed headphone and ASP shutdown in order, followed by a same-boot restart.
- Check note frequency, the four waveform shapes, stereo channel routing and polarity, noise correlation, and both sweep profiles, including volume changes during the linear sweep. Let a two-second noise take, a ten-second sweep, and the 30-second Bench Test finish in real guest time. Check representative PCM windows in all fourteen bench stages.
- Inject a failed codec unmute readback, verify silence and audio lockout, clear the injected fault, and retry Play on the same boot. The damaged-boot case separately checks that controls keep responding while audio is unavailable.
- Play a known WAV from a virtual SD card, run and stop a sine tool, then replay the WAV. Both music passes must reproduce the fixture at the I²S slot boundary.

These checks exercise the linked firmware, simulated USB, I²S data and timing, and the simulated codec control bus. Physical output levels and analog transients require a separate bench measurement. See [analog evidence](analog-evidence.md).

## v0.3.2 integration results

The seven linked Tools checks above passed with the 152 KiB Virtual Nano ELF. The initial 192 KiB build exposed two failures in simulation. Tools queued a tone during codec unmute verification, and switching a linear sweep to logarithmic missed a DMA deadline. Retesting the revised hardware ELF in the simulator passed both cases. The firmware now clocks silence through the checked unmute and tracks both sweep positions without a per-sample 64-bit division.

The Virtual Nano player shares compact Cortex-M3 copy routines between the C and EABI entry points to fit the existing memory layout. The [linked memory test](../../sim/tests/common/linked_memory.rs) executes the ELF symbols in the Thumb interpreter and checks overlap, alignment, boundary lengths, guard bytes and register preservation. Use the unstripped Virtual Nano ELF for this test.

The hardware IRQ build checks 512 words of its audio workspace per foreground pass on first play. The 96 kHz FLAC replay in the simulator reached the first nonzero sample at 497.6 ms on cold start and 457.7 ms on restart. Both test limits remain 500 ms. Check physical USB responsiveness during the larger batches on the bench.

With a locally built site, run `./scripts/web-smoke.sh` followed by `./scripts/nano-smoke.sh`. Chromium captured the 440 Hz tone, a coarse tuning step to 540 Hz, silence during pause, the retuned signal after resume and silence after Back. The same session played 30-second WAV and FLAC fixtures with zero output underruns and zero missing capture frames. These are offline results. Battery operation, physical controls, sustained hardware playback and electrical output remain unverified for this version.

## Physical Nano v0.3.3 volume fault

On a physical Nano, changing volume during a linear sweep locked out audio. The collected NTV1 detail word `0x633f3ab4` records a steady gain readback that exceeded the 15 ms budget in transfer 3 at 15,028 µs. Fault 72 records failure of the emergency mute sequence, which attempts verified mute with TX service and retries without it.

The steady Tools volume callback now polls the foreground DMA producer at 100 µs intervals during codec I²C, while IRQ DMA rearms TX independently. The control bus checks the elapsed deadline around service calls. If service fails mid-byte, it completes the current write byte or clocks out the read byte and sends its NACK. It then attempts STOP and checks for an idle bus before returning the fault. The timed-out update still faults. Emergency mute retains its separate budget and readback, and persistent failure still quarantines audio.

Build the private player from the repository root with `./scripts/build-dist.sh --verify` as described in the [hardware player build](../firmware/hardware-player-build.md). To run the host regression without a device:

```sh
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq --test native_output_stop
```

The scripted bus tests inject a deadline on every readback edge and during a write. They check the returned fault, completed STOP, and a subsequent verified mute. On a physical bench, use **Tools → Sweep → Linear**, adjust volume repeatedly with **Previous** and **Next** while playing, and check that the sweep completes with no gain deadline, DMA underrun, or lockout.

### Unloaded hardware retest

On December 21, 2026, the private 192 KiB build from `b9420fa` passed `./scripts/build-dist.sh --verify` on the third run. Earlier runs recorded one desktop callback underrun and then a browser wall-clock failure. The firmware hashes stayed identical. The final desktop and browser checks passed without changing the limits.

Full Loader readbacks on HW 1.0.0 matched the new primary and unchanged stock secondary. With the jack empty, USB Control reported codec IRQ route 2. The 10-second linear sweep completed all 480,000 frames at 48 kHz after five alternating volume steps starting with Previous. NTV1 recorded a 20,015 µs unmute, phase 4, zero underflows, no playback fault and no cleanup error. The original run entered phase 6 at 2,400 frames. This is a digital hardware result for one run. The test did not measure analog output or inject a physical bus fault.
