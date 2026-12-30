# v0.6.0 settings save diagnostic

## USB Control protocol

Send a 64-byte vendor HID feature report with version `1` at byte 0,
opcode `0x22` at byte 1, a little-endian sequence at bytes 2–3 and
zeroes in every byte from 4 through 63. A nonzero payload returns the
standard unsupported reply (`0xff`).

| Reply bytes | Value |
| --- | --- |
| 0 | Version `1` |
| 1 | Opcode `0xa2` |
| 2–3 | Echoed sequence |
| 4–7 | ASCII `CFG1` |
| 8–11 | Successful idle settings saves, little-endian `u32` |
| 12–15 | Successful forced settings saves, little-endian `u32` |
| 16–63 | Zero |

Both counters start at zero each boot and saturate at `u32::MAX`. The
idle counter records writes completed from the foreground idle save path.
The forced counter groups writes made during shutdown and entry to USB
File or USB DAC. Boot reads, unchanged settings and failed saves leave
both counters alone. The query reads the in-memory counters and issues
no storage commands. It is available while Control HID can serve reports,
including after USB-requested shutdown has quiesced in the simulator.

For a same-boot check on backed-up hardware, read the two counters in
Control, change a persistent setting, then leave the Nano idle in Control
past the two-second save delay. Read again and check for an idle increase
of one and an unchanged forced count. Take the second reading before
entering File or DAC or requesting shutdown.

## Linked verification

Run from the feature worktree root.

```sh
./scripts/player.sh build
export NANO_RX="$(./scripts/player.sh path)"
cargo run --offline --locked -p opendac-xtask -- verify-memory "$NANO_RX" --profile player
node scripts/audit-player-panics.mjs "$NANO_RX"
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  emmc_settings -- --ignored
cargo test --offline --locked --release -p opendac-sim --test dual_core \
  linked_player_profile_reports_live_and_retired_metrics -- --ignored --exact
```

The offline player verifier passed. Low RX ended at `0x03085a68`,
leaving 5,528 bytes before the high page against the 4,096-byte minimum.
The Loader margin was 32,768 bytes. Verification ELF SHA-256
`dc123b716964813fd397d9dbf14843fe2b08f25c242713f0a00410c6e4245606`.

The [settings counter regression](../../sim/tests/nano_endurance.rs)
observed `(0, 0)` at boot and immediately after changing the timeout to
30 seconds, then `(1, 0)` after waiting idle in Control. It changed the
timeout to 60 seconds and requested shutdown before the idle delay.
The quiesced device returned `(1, 1)` and the stored record contained the
new setting. A fresh boot from that image returned `(0, 0)`. An injected
short write left the older record and both counters intact. The test
also checked first- and last-payload-byte rejection and repeated reads.
The cold-boot persistence and interrupted-write recovery tests passed as
well, including the one-minute idle retry.

The [96 kHz FLAC regression](../../sim/tests/dual_core.rs) read CFG1
during active playback and passed its exact EOF and zero missed deadline
checks. These results cover linked guest behavior and offline layout.
USB File uses the same forced save path, but the counter regression
exercised it through USB-requested shutdown. Physical idle persistence,
power interruption and playback timing on Nano hardware still need
measurement.
