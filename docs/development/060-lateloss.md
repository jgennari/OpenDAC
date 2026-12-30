# USB File recovery when SD card detect arrives late

The operator reported that a Nano running the private primary from `6ab93a0` stayed in File after SD removal during an IRD1 `0x80` read batch. macOS confirmed both volumes were read-only. SD reads stopped completing, while a verified internal read and `diskutil eject` of Internal Storage succeeded. Unplugging USB and pressing Back also left the Nano in File. The installed image included the first [SD loss recovery](060-fileloss.md) from `bc4f224`. An [earlier playback removal](../verification/v060-matrix.md#card-removal-during-flac) recorded a worker SourceFault. The sequence of controller errors, GPIO edges, and USB packets on the latest physical run remains unverified.

## Firmware behavior

A controller error can invalidate the card before either GPIO detect register reports removal. File retires that LUN after the failed read, and later capacity checks return zero without consulting the card. While shared reset is deferred, the retained controller still owns the sticky GPIO detect latch. The File loop now samples that latch until it reports removal. The sample reads GPIO only and issues no SD command, reset, or wait. The failed bank stays discarded and the failed CSW retains its residue. A media error alone leaves removal recovery disabled.

Recovery still requires the dual read-only probe and an offered, accessed SD. An offered or accessed internal LUN needs a successful START STOP UNIT eject with a completed CSW. The firmware checks endpoint enable and the bulk-IN transfer-done bit before recording that eject. A host-side eject result alone cannot establish that this happened on the wire. With GPIO removal and safe internal eject established, the existing 750 ms grace period allows departure at the next idle BOT boundary. The File state checks for a command boundary without a pending CBW. The USB check also covers configuration, bulk OUT completion or stop, BOT reset, endpoint halts, EP0 activity, and pending bus reset or RX status. If a transfer remains abandoned, the host must finish it or recover BOT before handoff. The writable exit rules and checked release order stay intact.

Once that probe has confirmed SD loss, an absent GRF USB-present signal lifts the menu's Back lock even if DWC2 still reports B-session valid. This uses the current GRF level and gives the operator a manual exit after unplugging. The connected automatic handoff still uses the BOT and eject checks. The manual exit runs the usual checked disconnect and retires SDMMC1 before the deferred SD reset.

## Verification

```sh
cargo test --offline --locked -p opendac-board --features player --test usb_file
./scripts/player.sh build
player_elf="$(./scripts/player.sh path)"
cargo run --offline --locked --quiet --target-dir target -p opendac-xtask -- verify-memory "$player_elf"
node scripts/audit-player-panics.mjs "$player_elf"
NANO_RX="$player_elf" cargo test --offline --locked --release -p opendac-sim --lib linked_music_usb_file_ -- --ignored --nocapture
cargo fmt --all -- --check
git diff --check
```

All 18 packet tests and seven targeted linked File replays passed. The delayed-detect replay injects a data CRC fault with GPIO still reporting the card inserted. It checks the failed CSW, full residue and medium-error sense, reads nine internal sectors, and confirms that resetting BOT before the first eject CSW is consumed leaves the internal disk usable. The host completes a second eject and can still issue a command after the grace interval while GPIO reports inserted. When GPIO reports removal, an outstanding REQUEST SENSE can complete before handoff. The replay then checks Control enumeration, SD retirement, reserved RAM and idle audio.

With the same replay and a player rebuilt from the pre-fix firmware at `1841a0a` using `./scripts/player.sh build`, the final Control enumeration failed with `invalid OpenDAC Live USB string`. The baseline ELF SHA-256 was `74373cbd4de9e2e0de7c90abdb908db6e9d2f4f0d3d5b74f2884916f89f38e25`.

The unplug replay holds DWC2 B-session valid and drives GRF USB-present independently. Back is blocked when unplugged with only a media fault and when plugged in after confirmed SD loss. Unplugging after confirmed loss waits in File until Back, then returns to Control with the internal LUN still offered and without an eject CSW. The final Control enumeration failed with the same USB string error on the intermediate GPIO polling build without the GRF fallback.

The fixed ELF SHA-256 was `8067629e9779c9c7b7f6ee845d1406c6166c7c2f69d17c222720fbed8b7976a7`. The linked memory gate passed with 4,180 bytes free in low RX, 84 above the 4,096-byte minimum. The panic audit completed with eight direct application sites and three indirect calls in crash-path functions.

No device was used. The replay checks a modeled fault and detect sequence. Physical detect timing, macOS volume cleanup, the last CBW and CSW, and audio timing on hardware remain unverified. The full host suite and distribution checks are left to integration.
