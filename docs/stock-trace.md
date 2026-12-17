# Stock audio instrumentation

Run `./scripts/stock-trace.sh` from the repository root with the local 1.6.0 backup. An optional argument selects a different copy of the same verified slot. The default environment uses `target/board-venv/bin/python` (override with `PYTHON`), Unicorn, pyelftools, Capstone from `target/ref` or the Python environment, and Clang with ARM support. The script reads a regular file, runs offline and prints the new output directory under `target/`.

| Output | Meaning |
| --- | --- |
| `hooks.json` | 51 instruction sites checked against the slot hash and decoded Thumb instructions. The manifest includes possible GPIO, clock, delay, transport and shutdown observations. Only three calls are redirected in the emulator. |
| `startup.jsonl` | Unmodified M0+4162 replay with successful simulated transfers, centered balance and zero gain/filter settings bytes. The [startup model](../board/research/trace_startup.py) checks 41 writes, 7 reads, 7 delay arguments and 6 GPIO calls. Six settings combinations run in the self-test. |
| `probe.json` | [Thumb probe](../board/research/trace_probe.S) capture of 55 driver returns in the same replay. Each read uses separate selector and receive calls. The test compares decoded records with the baseline and checks that the observed stock calls are unchanged. |
| `exit.jsonl` | Six [teardown cases](../board/research/trace_exit.py) with and without instrumentation. The USB cases start at M0+19ae6 with r8=0 and an empty or single-M33 list. Two cases enter the M33 callback directly. GPIO, the F1 event handler, cleanup and controller calls are stubbed. The test models a writable low word for the list tail store. |

## Reading a capture

The [recorder](../board/research/recorder.S) writes a 12-byte header followed by 16 bytes per slot. A full buffer retains the earliest records and counts drops. Decode a complete, quiescent buffer with `python3 board/research/recorder.py SNAPSHOT`. The startup fixture reserves 892 bytes. Tick is the synthetic event index, shared by both phases of a read. It carries no elapsed-time information.

For these probes the event is the M0 call offset, expressed as an integer in JSON. Arg0 packs the 24-bit register in bits 31–8. Its low byte holds the write value (+155bc), zero for a selector (+15614), or the destination byte after receive (+15622). Arg1 preserves the driver's raw 32-bit return. Check both read statuses before accepting data. The isolated receive-failure test leaves 0xa5 in the destination and stock returns that stale byte. A separate selector-failure test verifies that even a subsequent successful receive cannot hide the earlier error in the recording.

In the USB teardown with an active M33 stream, GPIO2.2 goes low before the resident GPIO1.4 and GPIO2.2 low requests. Without the active callback only the resident pair remains. In the two-error case all four codec write requests still occur, but only the first two reach the driver. Hardware capture therefore needs wrapper requests alongside driver returns to identify skipped transfers.

## Before a device run

The probe's code location, SRAM buffer and tick word are emulator fixtures. No free space there has been established on the Nano. The shim adds up to 36 bytes of stack use after each driver return and samples the payload from the wrapper stack. Verify stack headroom, buffer ownership across overlays and interrupts, payload lifetime, and a calibrated timer source before porting it. Test [trace retrieval](trace-return.md) separately with a known record. A single 512-byte sector cannot hold the full startup snapshot. The first small export test would only verify transport.

The replay excludes the physical bus, real clock timing, rail behavior and amplifier output. Keep independent headphone power disabled pending the [rail checks](stock-rails.md#recommendation).
