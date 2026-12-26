# Foreground session ownership

The IRQ player's [session owner](../../board/src/bin/player/session.rs) controls the [SYSRAM0 overlay](../../board/player.ld). The crash breadcrumb publishes the current owner. USB Control remains available during local playback for input and diagnostic reports. HID polling does not borrow the overlay.

| Owner | Admission and release evidence |
| --- | --- |
| Control | Owns no playback overlay or card. It can start SD admission, Live Signal Tools, or a USB personality. |
| Music | Inherits the card from SD remount and owns the local arena through source prefill, playback and teardown. The native player verifies codec mute and release when using the codec, stops the renderer and DMA, retires SD, retires the CAL worker when one was started, and restores the audio route and clocks. An idle library retains ownership of its card until checked retirement. |
| Live Signal Tools | Acquires after checked retirement of a mounted Music card. Tool shutdown verifies codec and renderer release before restoring the audio route and clocks. Subsequent local card access remounts before issuing reads. |
| USB DAC | Acquires after local audio and storage release. Its FIFO workspace is overlaid on the local frame arena. Leaving requires the checked codec shutdown, idle audio hardware and a USB soft-disconnect readback. |
| USB File | Acquires after the local filesystem and card retire. Its sector buffer is overlaid on the local frame arena. Leaving withdraws the LUN and requires checked SD reset and card-clock gate readbacks. Early card loss, preparation failure and failed reads preserve the controller's retirement result. |
| SD remount | Owns the controller during card preparation and FAT admission. It hands the card directly to Music on success or retires it before returning to Control. Same-card remount keeps the removal edge latched. |
| Quiescent | Terminal until reset. The foreground requests this state after the active owner unwinds. It verifies audio idle, cancels pending work and retires any mounted card. Power policy can blank the display after this state is reached. |

An unverified release retains the failed mode in the crash breadcrumb and blocks new owners until reset. Native teardown faults also remain visible through the existing NTV1 status report. A partially completed arena probe is restarted after a USB personality can reuse its test words.

## Exercise the transitions

Build and run from the repository root.

```sh
./scripts/player.sh build
export NANO_RX="$(./scripts/player.sh path)"
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq --test session_owner --test usb_personalities
cargo test --offline --locked -p opendac-board --lib --features audio-engine-output-irq sd::
cargo test --offline --locked --release -p opendac-sim --lib nano::session_tests:: -- --ignored
cargo test --offline --locked --release -p opendac-sim --test audible linked_music_tools_music_transition -- --ignored --exact
cargo test --offline --locked --release -p opendac-sim --test nano_endurance eject_during_play_and_reinsert -- --ignored --exact
```

Open Music with an inserted card, then leave the library and select USB File. Back returns to Control. Select USB DAC and return with Back, then reopen Music to remount the library. The linked regression follows this sequence and reads the session breadcrumb and modeled SD reset and card-clock gate. The linked Music → Live Signal Tools → Music regression checks modeled PCM and codec mute at the transitions. The controller tests cover an outstanding CMD17 and refused reset or clock-gate writes. The owner tests exercise permanent lockout after an unverified release.

The USB transition test selects USB DAC without streaming packets. In File it checks a nine-sector BOT read across an eight-sector bank and single-sector tail, resets mid-read, repeats the read at Full-Speed with identical data and ejects the virtual card. It writes and reads back nine sectors on the virtual internal disk at each speed, then ejects both disks. It models a UTMI controller with both dedicated and shared TX FIFOs and injects the two negotiation outcomes. The USB personality host tests exercise packet buffering and read-only BOT logic. Simulator results and reset, gate, DMA and codec readbacks are digital evidence. Physical codec rails, SD signal levels, device enumeration and analog mute require bench verification. The unified 192 KiB player runs on both emulator and hardware; the flashable `.candidate` slot image is private.
