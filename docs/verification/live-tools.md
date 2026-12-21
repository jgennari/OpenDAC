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
