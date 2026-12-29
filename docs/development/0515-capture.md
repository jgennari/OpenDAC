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
NTV1 at roughly 100 ms intervals, PRF1 when supported, SD01 when the final
NTV1 sample indicates idle or a terminal phase, then health, crash and power.
Starting at byte 8, PRF1 carries worst decoder time (µs), worst SD read time
(µs), minimum ready audio (µs), and missed deadlines as four little-endian
u32 values. Each field can independently use `0xffffffff` for unavailable.

Requests start at sequence 1. The matching unsupported PRF1 reply on v0.5.14
consumes a sequence and is omitted from stdout. A USB error or invalid required
reply ends the command with a nonzero exit status and leaves a partial trace.
Keep the raw trace with the private bench record.

The fake HID checks cover request selectors, reply validation, sequence and
output format, optional reports, stale replies and transport failures.

```sh
cargo test --locked -p opendac-sim --bin opendac-sim qualify
```
