# v0.5.7 player RAM lifetimes

The standard IRQ player assigns the codec arena to one foreground session at a time. The listing cache has a separate address range and a mount-scoped lifetime. Core B has its own decoder workspace, shared by FLAC and MP3 across successive launches.

| Half-open range | Owner and lifetime |
| --- | --- |
| `0x03004000–0x03008000` | The boot proof fills, checks and clears all 16 KiB synchronously before publishing Control. The first media use initializes `NativeCard` and `Media` in place at the start of scratch. That storage persists until reset, including while USB owns the codec arena. The linker still exports a 2 KiB PCM reservation at the base of scratch. The IRQ player puts its DMA buffers in the codec arena and starts `NativeCard` at the scratch base. |
| `0x03007000–0x03007fe0` | Scratch tail available to the three listing page slots. The slots are fields of `Folders` and can extend into this tail. Mount and close reset the pages, prefetch, catalog and browser keys. Resetting validity permits the backing bytes to persist. The adjacent 32-byte line at `0x03007fe0` belongs to the CAL diagnostic marker after the boot proof. |
| `0x03010000–0x03021400` | Core A playback arena. The linker divides this prefix into a 37 KiB frame region and a 32 KiB compressed ring region. The current native layout uses both regions for DMA descriptors and sample blocks, staging, timer, PCM reserve and source input. Live Tools also places its generator in the input area. The incremental arena proof checks the full combined allocation through FAT before typed use. |
| `0x03021400–0x03021c00` | FAT link-cache reservation, separate from the DMA workspace. The native track start clears the initialized cache keys before compressed or WAV file polling consumes them. This cache is separate from the browser listing slots. |
| `0x03010000–0x03010800` | USB overlay at the start of the codec arena. USB File initializes a 512-byte sector buffer. USB DAC initializes its bounded PCM queue and lends it to the stream producer. A switch resets the progress of an interrupted arena probe before USB can overwrite the probe's patterns. A completed probe remains valid and a failed probe remains failed. |
| `0x01000000–0x0100d400` | Core B vectors, stack, mailbox/context and a 37 KiB decoder workspace starting at `0x01004000`. Core A stages the state while CAL is in reset, clears the decoder workspace, then releases CAL with one codec selected. Retirement verifies CAL reset and gating before a subsequent launch can reinitialize the workspace. The executable mirror in HIGHRAM1 has its own lifetime. |
| `0x0300a000–0x0300b000` | Retained crash record, current session breadcrumb and emergency stack. Core A parks after the crash path. A new boot can read the retained record through Control. |

Sources for the addresses and owners are the [linker](../../board/player.ld), [startup proof](../../board/src/bin/player/size.rs), [media storage](../../board/src/bin/player/media.rs), [arena probe](../../board/src/bin/player/media/playback.rs), [native arena](../../board/src/bin/player/native.rs), [USB modes](../../board/src/bin/player/usb/modes.rs), [CAL worker](../../board/src/decode_core/hardware.rs) and [crash path](../../board/src/bin/player/crash.rs).

## Release boundaries

- Control publishes the initial owner after the boot proof. SD mount acquires `SdRemount` and publishes Music only after a successful mount. Native playback holds its buffers through codec mute, tail retirement, DMA abort, output release, SD retirement and CAL retirement. The foreground session may stay Music for browsing or reopen the same card after the native clock transition.
- USB mode entry cancels pending tools, checks audio idle, and closes media before acquiring USB File or USB DAC. Close retires the SD controller if mounted and resets the mount-scoped browser state. USB File withdraws its LUN before releasing SD. USB DAC calls through the output teardown before returning from its producer. Returning to Control requires verified mode-specific teardown and USB disconnect.
- A failed release retains ownership. For example, stuck DMA disarms the IRQ path and quarantines native playback. The foreground loop skips USB switching and Control refuses Loader entry. Standby and Loader use the same checked audio and media retirement to acquire `Quiescent`. Standby wake reopens Control.
- A panic takes the emergency path and parks. In the simulated warm handoff, retained scratch is cleared by the new boot proof. The codec arena can still contain prior DMA data until a new owner initializes it. The crash breadcrumb reports the owner at the fault.

See [session state](../../board/src/bin/player/session.rs), [quiescence](../../board/src/bin/player/device/session.rs) and the [firmware memory map](../firmware/memory-map.md).

## Linked simulator evidence

Eight targeted linked tests passed using the standard IRQ ELF built from firmware at `c0756ae`. Its SHA-256 was `edaef6bb9c0096bb18099d6a6c80fe2e723ed3442089f68653d8746cdbc175be`. Run the same checks from the repository root.

```sh
./scripts/player.sh build
cargo test --offline --locked --release -p opendac-sim --lib nano::session_tests -- --ignored
cargo test --offline --locked --release -p opendac-sim --lib nano::crash_tests -- --ignored
cargo test --offline --locked --release -p opendac-sim --test nano linked_usb_dac_pcm_and_panel -- --ignored
cargo test --offline --locked --release -p opendac-sim --test nano_endurance mixed_album_auto_advances_and_restarts -- --ignored
cargo test --offline --locked --release -p opendac-sim --test standby wheel_standby_retires_active_playback_and_wakes_on_a_fresh_click -- --ignored
```

- [Session tests](../../sim/src/nano/session_tests.rs) seed all scratch before boot, check that startup clears it, visit a nested listing and produce 96 kHz PCM. They check TX, DMA, IRQ, codec mute and CAL retirement before USB entry. USB File zeroes exactly the first 512 bytes of the previous native overlay and releases SD on exit. USB DAC visibly initializes the same overlay, then returns to Control. The replacement card produces its own listing and 88.2 kHz PCM. The reserved 20 KiB guard is checked at each stage.
- The same tests inject a stuck DMA transfer while Music owns the arena. The firmware retains Music ownership and the arena contents, closes the IRQ path, mutes the output and refuses the Loader request after USB navigation inputs.
- [Crash tests](../../sim/src/nano/crash_tests.rs) retain scratch, crash and codec SRAM through a fresh CPU and peripheral model. They check that the panic stops TX and DMA, that warm boot clears stale scratch and preserves the crash record, and that the idle startup leaves stale arena bytes alone. The CAL panic replay checks the fault notification boundary.
- The [USB DAC replay](../../sim/tests/nano.rs) separately sends endpoint PCM, checks both digital slots and tests bus reset and return to Control. The [mixed album replay](../../sim/tests/nano_endurance.rs) exercises repeat playback of FLAC, WAV and MP3 against the linked player. The [standby replay](../../sim/tests/standby.rs) checks retirement during active WAV playback and a fresh wheel click to wake.

USB File evidence here exercises sector-buffer initialization, SD ownership and mode exit. The recorded transitions come from modeled peripherals and SRAM. Physical ownership across Loader return, electrical reset and power cycling remains open, including the [185 KiB gap and reserved 20 KiB](cache-20k-handoff.md).
