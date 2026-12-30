# CAT1 catalog ownership

USB Control request `0x23` uses a 64-byte HID feature report. Byte 0 is
protocol version 1, byte 1 is the opcode, bytes 2–3 hold the little-endian
sequence, and bytes 4–63 must all be zero. A nonzero payload returns the
standard error opcode `0xff`.

| Reply bytes | Value |
| --- | --- |
| 0–3 | Version 1, opcode `0xa3`, echoed sequence |
| 4–7 | `CAT1` |
| 8 | 1 if the mounted catalog's actual `Storage` mount pointer equals the linker reservation start, otherwise 0 |
| 9 | 1 if the catalog walk's existing completion flag is set, otherwise 0 |
| 10–11 | Little-endian count of records currently retained in that catalog |
| 12–63 | Zero |

Bytes 8–11 are all zero when there is no mounted catalog. The count can
include a restored snapshot while the walk verifies it. The query uses
a safe pointer comparison and reads existing counters in place. It
performs no filesystem work and returns no addresses or track metadata.

## Reproduction

Build the baseline at `1540589` before applying the change and save its
ELF. After applying the change, build and check the updated ELF.

```sh
./scripts/player.sh build
cp "$(./scripts/player.sh path)" target/060-catproof-baseline.elf
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory target/060-catproof-baseline.elf

# After applying CAT1
./scripts/player.sh build
elf=$(./scripts/player.sh path)
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf"
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test nano_endurance browse_full_catalog_during_playback -- --ignored --exact --nocapture
```

To check that the regression detects an absent CAT1 handler, run the same
test with `NANO_RX="$PWD/target/060-catproof-baseline.elf"`. The baseline
returned `0xff` to the valid CAT1 request.

## Evidence and limits

The updated linked test passed. It checked zero fields before mount and
after eject, rejection of a nonzero last payload byte, ownership with 32
tracks and a completed walk during WAV playback, and ownership with three
tracks after remount. It verified the WAV signal during the HID exchange
and counted 330,000 valid WAV frames during the navigation sequence.

The offline memory gate passed. Low RX headroom fell from 4,988 B to
4,804 B, a cost of 184 B against the 200 B target. The gate requires
4,096 B. The 131,072 B catalog reservation and 32 B compile-time Scratch
gap held.

The linked replay exercises simulated hardware. CAT1 reports the
firmware's view of ownership at the time of the query. Physical SRAM
aliasing, worst-case USB service latency, and analog continuity remain
unmeasured.
