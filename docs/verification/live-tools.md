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
- Check note frequency, the four waveform shapes, stereo channel routing and polarity, noise correlation, and both sweep profiles. Let a two-second noise take, a ten-second sweep, and the 30-second Bench Test finish in real guest time. Check representative PCM windows in all fourteen bench stages.
- Inject a failed codec unmute readback, verify silence and audio lockout, clear the injected fault, and retry Play on the same boot. The damaged-boot case separately checks that controls keep responding while audio is unavailable.
- Play a known WAV from a virtual SD card, run and stop a sine tool, then replay the WAV. Both music passes must reproduce the fixture at the I²S slot boundary.

These checks exercise the linked firmware, simulated USB, I²S data and timing, and the simulated codec control bus. Physical output levels and analog transients require a separate bench measurement. See [analog evidence](analog-evidence.md).

## v0.3.2 integration results

The seven linked Tools checks above passed with the 152 KiB Virtual Nano ELF. The initial 192 KiB build exposed two failures in simulation. Tools queued a tone during codec unmute verification, and switching a linear sweep to logarithmic missed a DMA deadline. Retesting the revised hardware ELF in the simulator passed both cases. The firmware now clocks silence through the checked unmute and tracks both sweep positions without a per-sample 64-bit division.

The Virtual Nano player shares compact Cortex-M3 copy routines between the C and EABI entry points to fit the existing memory layout. The [linked memory test](../../sim/tests/common/linked_memory.rs) executes the ELF symbols in the Thumb interpreter and checks overlap, alignment, boundary lengths, guard bytes and register preservation. Use the unstripped Virtual Nano ELF for this test.

The hardware IRQ build checks 512 words of its audio workspace per foreground pass on first play. The 96 kHz FLAC replay in the simulator reached the first nonzero sample at 497.6 ms on cold start and 457.7 ms on restart. Both test limits remain 500 ms. Check physical USB responsiveness during the larger batches on the bench.

With a locally built site, run `./scripts/web-smoke.sh` followed by `./scripts/nano-smoke.sh`. Chromium captured the 440 Hz tone, a coarse tuning step to 540 Hz, silence during pause, the retuned signal after resume and silence after Back. The same session played 30-second WAV and FLAC fixtures with zero output underruns and zero missing capture frames. These are offline results. Battery operation, physical controls, sustained hardware playback and electrical output remain unverified for this version.
