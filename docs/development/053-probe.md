# Private Nano RAM observation for v0.5.3

> Historical v0.5.3 experiment. Its commands and symbol names apply to that tag only. v0.5.4 uses [one player memory layout](player-recipe.md#player-memory).

The board feature `ram-observe` enables the `RAM1` diagnostic on the
IRQ player. Keep the enabled firmware and capture logs private. The
[handoff investigation](cache-20k-handoff.md) describes why physical
qualification is still needed.

At the first Rust entry after Reset installs the stacks and exception
vectors, the probe captures a baseline before DAC initialization, the
RX64 proof, and peripheral setup. The probe uses the Loader handoff's
existing SYSRAM0 clock state. Each sample reads all 5,120 aligned
little-endian words in ascending address order in
`[0x0300b000, 0x03010000)`. The checksum starts at `0x811c9dc5` and
updates as `(checksum XOR word) * 0x01000193` modulo 2³². The sample also
retains the words at `0x0300b000` and `0x0300fffc` from the same pass.
All accesses to the interval by the probe are volatile reads.

## USB Control exchange

Use the existing 64-byte unnumbered HID feature reports on interface 0.
Send SET_REPORT and then GET_REPORT with feature report type 3 and ID
0 (`wValue = 0x0300`). A HID API that takes an explicit report-ID byte
uses a leading zero before the payload. The offsets below count from
the payload's protocol version byte.

Send `01 1d SS SS` followed by 60 zero bytes, where the two `SS` bytes
are the little-endian sequence number. Verify the reply is 64 bytes
and check its version, opcode, sequence, signature, and status.

| Offset | Size | Reply |
| ---: | ---: | --- |
| 0 | 1 | Protocol version `0x01` |
| 1 | 1 | Reply opcode `0x9d` |
| 2 | 2 | Echoed sequence |
| 4 | 4 | ASCII `RAM1` |
| 8 | 1 | Status `0` for complete or `1` for busy |
| 9 | 3 | Reserved zeros |
| 12 | 12 | Boot checksum, first word, last word |
| 24 | 12 | Fresh checksum, first word, last word |
| 36 | 28 | Reserved zeros |

All sample fields are little-endian 32-bit words. A complete reply
includes both samples. Each accepted SET_REPORT takes one fresh
sample. GET_REPORT retrieves that saved reply. A busy reply has zero
sample fields and performs no scan. Stop playback and leave Now
Playing, allow teardown to finish, and make the request in USB Control
with no transport or local tool pending or active. Shutdown and Loader
return also block sampling. Ordinary builds return the existing
unsupported-command response for this opcode.

Record the boot and fresh tuples at idle, including after returning
to Control from each qualified transition. Capture a new boot tuple
after each reset. Any unexpected change stops the experiment. A stable
tuple is evidence about observed contents. Review possible readers and
aliasing and follow the [hardware gates](cache-20k.md#is-0x0300b0000x03010000-available)
before allocating the range.

## Offline build and checks

Build with the regular Cortex-M3 player flags and add the board
feature `ram-observe`. Preserve the static memory gate and run linked
replay and stack checks on the exact diagnostic ELF before bench use.
The [player recipe](../../xtask/src/player.rs) specifies the release
profile and compiler flags. The host library checks also run with
`cargo test --offline --locked -p opendac-board --features ram-observe`.

The feature-enabled build at the initial trial baseline linked with
3,536 B free before the proof page, compared with 4,104 B in the
regular player. The 4,096 B gate therefore requires another 560 B
of headroom before bench use. Rerun verification after the space
recovery. The regular player passed the static memory gate.

Use the isolated recipe after the size change. The linked simulator test seeds every word and changes one interior word between observations. It checks the boot sample, both live samples and all 5,120 words after each report.

```sh
./scripts/player.sh build --ram-observe
./scripts/player.sh bench-check --ram-observe
NANO_RX="$(./scripts/player.sh path --ram-observe)" cargo test --offline --locked --release -p opendac-sim --lib private_ram_observation -- --ignored
```
