# USB File recovery after SD removal

On Nano HW 1.0.0 running `da80e99`, macOS reported both disks read-only in the IRD1 `0x80` probe. The operator removed the card during an uncached SD read. SD completions stopped for over 120 seconds, the SD volume remained listed, and `diskutil eject` for that disk hung. The internal disk still returned its settings data in 63 ms and ejected normally. Those observations do not identify the last CBW, data packet or CSW on the wire.

## Recovery behavior

File records an SD removal only when the controller reports `Removed` through the card-detect path during a capacity check or read. In IRD1 `0x80`, recovery requires that the SD was offered and accessed. An SD read interrupted by removal discards its failed bank and ends with a short transfer, failed CSW and the residue for unsent bytes. REQUEST SENSE reports medium absent. The invalidated SD session stops issuing card commands. When both controllers are open in this probe, File defers the shared SD reset and checked SD retirement until after it releases SDMMC1. The linked model resets both controllers on that CRU write, so an immediate reset broke the next internal read. A card missing at startup, an offered SD with no host access, or an ordinary media error cannot trigger this recovery.

An internal disk that was offered or accessed still requires a successful eject CSW acknowledged by the host. The File loop keeps servicing both the menu and USB, including internal I/O, while the internal disk is mounted. After the existing 750 ms grace period, recovery returns to Control at an idle BOT boundary. Pending CBWs, data, CSWs, endpoint halt recovery and EP0 activity defer the handoff. A BOT or bus reset can clear an abandoned command, but it cannot turn an interrupted internal eject into an acknowledged one. The recovery has no force-disconnect timer. If the host leaves a transfer pending without consuming it or resetting BOT, or never acknowledges the internal eject, the device stays in File mode. Writable File and the internal-only read probes retain their existing exit policy.

## Physical follow-up

1. Use a backed-up SD and keep the Nano audio jack empty. Arm IRD1 `0x80` with a zero-filled Control report using opcode `0x20`, bytes 4–7 set to `IRD1`, and byte 8 set to `0x80`. Check the `0xa0` echo, enter File, and verify that macOS reports both disks read-only. Record the installed firmware and link speed.
2. Start an uncached sequential SD read and remove the card while the read is active. Keep the internal disk mounted past the grace period and read a known internal file. Record the read result, USB identity and both host disk states.
3. Eject the internal disk normally. Record whether Control reappears without wheel input or cable removal. If it stays in File, record whether the host received the eject CSW and whether it completed or reset outstanding BOT traffic. Capture the last CBW and CSW by tag and LUN when instrumentation is available. Record macOS volume cleanup separately from the Nano handoff.

The host and linked tests cannot establish macOS volume cleanup, physical card-detect latency or the host's reset behavior after losing a read. No Nano was used for this change.

## Verification commands

```sh
cargo test --offline --locked -p opendac-board --features player --test usb_file
cargo test --offline --locked -p opendac-board --lib --features audio-engine-output-irq sd::
./scripts/player.sh build
player_elf="$(./scripts/player.sh path)"
cargo run --offline --locked --quiet --target-dir target -p opendac-xtask -- verify-memory "$player_elf"
node scripts/audit-player-panics.mjs "$player_elf"
NANO_RX="$player_elf" cargo test --offline --locked --release -p opendac-sim --lib linked_music_usb_file_ -- --ignored --nocapture
git diff --check
```

## Results

- All 18 USB File packet tests passed. The removal regression delivers 32 sectors before failing the final bank with 512 bytes of residue, verifies the surviving internal read, and checks that a transient fault and probes `0` and `8` cannot use removal recovery.
- All 56 SD tests and all five linked File replays passed. The new High-Speed linked replay removes the card during an active SD data phase, receives a failed CSW with full residue, and reads all nine internal sectors after the grace period. It resets BOT during the first internal eject, verifies internal reads still work, then acknowledges a second eject. It holds a subsequent REQUEST SENSE through the grace period, completes it, and verifies Control, SD retirement, reserved RAM and idle audio.
- The linked ELF SHA-256 was `df67c2b20f8af29dde1ae5c0be710d06c52b6768e7ebe5f46dea568b86cc9e76`. The memory check passed with 5,020 bytes before the high page against a 4,096-byte minimum. The player panic audit passed.
