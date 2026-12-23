# Private Nano RAM pattern probe for v0.5.3

> Historical v0.5.3 experiment. Its commands and symbol names apply to that tag only. v0.5.4 uses [one player memory layout](player-recipe.md#player-memory).

The opt-in board feature `ram-pattern` extends [RAM1 observation](053-probe.md).
Use the private ELF with the linked simulator offline. The regular player
and the observation-only player omit the pattern request.

## Host report format

The host report is a 64-byte unnumbered HID feature report on Control
interface 0. Offsets count from the protocol version byte. For a HID API
that takes a report-ID byte, prefix the request with zero.

| Offset | Request |
| ---: | --- |
| 0 | Protocol version `0x01` |
| 1 | Pattern opcode `0x1e` |
| 2–3 | Little-endian sequence |
| 4 | Page index `0`–`4` |
| 5–12 | ASCII key `WRAMPAT1` |
| 13–63 | Zero padding |

For example, construct a request for page 2 and sequence `0x1234` in Node
with `Buffer.from([1, 0x1e, 0x34, 0x12, 2, ...Buffer.from("WRAMPAT1"), ...Buffer.alloc(51)])`.
In the simulator, SET_REPORT uses `bmRequestType=0x21, bRequest=0x09`,
and GET_REPORT uses `bmRequestType=0xa1, bRequest=0x01`. Both use
`wValue=0x0300, wIndex=0, wLength=64`. SET_REPORT runs the test and
GET_REPORT retrieves the saved reply.

Validate the response length, version, opcode `0x9e`, echoed sequence,
ASCII signature `RPT1` at offsets 4–7, and echoed page at offset 9.
Offset 8 holds the status. Offsets 10–63 are zero.

| Status | Meaning |
| ---: | --- |
| 0 | Selected page passed and was restored |
| 1 | Sampler busy or the session does not own Control |
| 2 | Wrong key, invalid page or nonzero padding |
| 3 | Fresh RAM1 tuple differs from the boot tuple |
| 4 | Pattern or alias check failed and restoration verified |
| 5 | Restoration verification failed |
| 6 | An earlier test failed. Reset is required to clear the latch |

The key confirms write intent. Statuses 1–3 and 6 perform zero writes to
the candidate interval.

## Coverage

The selected page starts at `0x0300b000 + index * 0x1000`. The request
requires the RAM1 idle checks, unblocked Control ownership and a fresh
tuple equal to the boot tuple. In each 32-word window it saves every
original word on the stack, writes the address times `0x9e3779b1` modulo
2³², then tests the inverse. Each write phase uses a data synchronization
barrier before readback. During both patterns and after restoration it
checks the surrounding window words, the words immediately outside both
ends of the five-page interval and a checksum of every candidate word
outside the active window. It restores and verifies each window before
moving on. The final RAM1 tuple must still match boot.

On failure the probe attempts to restore the entire active window,
stops before writing another window and latches writes off for that
boot. It issues stores only within the selected page. Guard reads and
the checksum detect changes within their coverage. A physical fault can
prevent restoration, and this checksum-based check has finite coverage.

## Offline verification

Use the [player compiler recipe](../../xtask/src/player.rs) with the
`ram-pattern` board feature and a separate Cargo target directory.
Point the simulator at that exact ELF.

```sh
./scripts/player.sh build --ram-pattern
./scripts/player.sh bench-check --ram-pattern
NANO_RX="$(./scripts/player.sh path --ram-pattern)" \
  cargo test --offline --locked --release -p opendac-sim --lib private_ram_ -- --ignored
```

The simulator seeds every word before boot, verifies restoration for
each page, checks malformed and disallowed requests, and changes each
outer guard and a word in another page while a pattern is live to verify
restoration and the failure latch. Keep the ELF and logs private.

The offline pattern ELF passed the static layout gate with 4,212 bytes
before the proof page. The seeded simulator tests passed with intact
stack floors. These results cover the linked simulator and static
layout. Physical aliasing and analog output remain unmeasured.
