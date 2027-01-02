# Live HID qualification capture

Connect one Nano in OpenDAC Live mode and close other HID clients. Follow the
[unloaded bench routine](../verification/nano-bench.md) and use the Nano's
physical controls. When prompted, start playback and stop before the sampling
window ends if stack watermarks are needed.

```sh
cargo run --locked -p opendac-sim -- --device-qualify 60 > qualification.trace
```

Use an integer duration from 1 to 3600 seconds. Each stdout line contains
decimal elapsed monotonic milliseconds, a space, and 128 hexadecimal digits
for one raw 64-byte HID reply. Capture order is health, crash, power, route,
NTV1 at roughly 100 ms intervals, PRF1 when supported, PEQ1, SD01 when the
final NTV1 sample indicates idle or a terminal phase, then health, crash and
power. See the [PEQ1 wire layout](#peq1-wire-layout).
Starting at byte 8, PRF1 carries worst decoder time (µs), worst SD read time
(µs), minimum ready audio (µs), and missed deadlines as four little-endian
u32 values. Each field can independently use `0xffffffff` for unavailable.

Requests start at sequence 1. The matching unsupported PRF1 reply on v0.5.14
consumes a sequence and is omitted from stdout. The PEQ1 slot records a
matching zero-payload `0xff` reply on firmware that rejects the query.
A USB error or invalid reply ends the command with a nonzero exit status and leaves a partial trace.
Keep the raw trace with the private bench record.

The fake HID checks cover request selectors, reply validation, sequence and
output format, optional reports, stale replies and transport failures.

```sh
cargo test --locked -p opendac-sim --bin opendac-sim qualify
```

## PEQ1 wire layout

Send version 1, opcode `0x25`, the little-endian 16-bit sequence and a
zero payload. The read-only reply echoes the version and sequence with opcode
`0xa5`. Bytes 4–7 contain `PEQ1`. Fourteen little-endian `u32` words
start at byte 8. An all-zero word payload means there is no PEQ session
snapshot. An uninitialized PEQ renderer can also reply with these exact
words:

```text
[0, 0, 0, 0, 0xfff00000, 0, 0, 0, 0, 0, 0, 0, 0, 0x1ffff]
```

Words 4 and 13 encode the unavailable reserve and deadline metrics. The
host reports this snapshot as unavailable and marks an otherwise passing
run incomplete when `--expect-peq-sections` is set. Other nonzero
payloads with a zero sample rate are invalid. The report remains readable
after normal playback retirement.

| Word | Meaning |
| ---: | --- |
| 0 | Output sample rate in Hz |
| 1 | Settled revision in the most recently completed staging block |
| 2 | Latest DMA-published revision |
| 3 | Latest DMA-retired revision |
| 4 | Retired mode in bits 0–7 (Off 0, Wet 1, Dry 2, Skip 3, Error 4), ramp-in-progress flag at bit 8, reserved zero bits 9–15, retired active sections in bits 16–19, minimum published unretired source frames in bits 20–31 (`4095` means unavailable) |
| 5–7 | Peak DSP slice, peak accumulated DSP time per block and peak renderer service in 48 MHz SysTick ticks |
| 8 | Peak direct DMA poll gap in µs |
| 9 | Peak block start-to-publication time in µs, including time waiting in a private bank |
| 10 | Peak time from a blocked publication attempt to DMA block acceptance in µs |
| 11–12 | Cumulative output clips and internal rail events |
| 13 | Minimum ring plus staging frames in bits 0–15 (`65535` means unavailable), deadline-miss flag at bit 16, underflows in bits 17–23 (saturates at 127), and unavailable-publication observations in bits 24–31 (saturates at 255) |

The renderer initializes its deadline metric to unavailable and encodes
that state as a set flag. Interpret it alongside PRF1. The published
minimum starts after the first source block retires and excludes EOF drain.
A retired Wet section count describes a settled cascade on DMA-retired PCM.
The I²S FIFO can still hold the tail of a retired block.
