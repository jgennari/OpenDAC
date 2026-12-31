# Host qualification report

`scripts/qualify-report.mjs` exports `analyze(traceString, expectedPeqSections)` for a JSON-safe report
and `markdown(report)` for a readable bench record. The caller supplies UTF-8
text with one `<elapsed_ms> <128 hex characters>` record per line. Elapsed time
uses nondecreasing whole milliseconds. Use raw 64-byte HID replies with the
version and sequence header, starting at sequence 1.

Capture health, crash, power and route first, followed by one or more NTV1
samples. The optional slots are PRF1 timing, PEQ1 timing and status, then
idle SD01 stack watermarks. Repeat health, crash and power to close. A single missing sequence in the
optional PRF1 slot is allowed for firmware that does not implement the request.
PRF1 uses opcode `0x21` with zero payload. The `0xa1` reply has `PRF1` at bytes
4–7 and four little-endian u32 values starting at byte 8. They are worst decoder
time in µs, worst SD read time in µs, minimum ready audio in µs and missed
deadlines. `UINT32_MAX` means unavailable and becomes JSON `null`. A reported
zero is preserved. PEQ1 is optional unless the caller supplies an expected
section count. The check uses the retired Wet mode and section count at the
final playback rate. [PEQ1 field definitions](0515-capture.md#peq1-wire-layout)

A pass covers the sampled digital checks. It requires both endpoint sets,
advancing device uptime, comparable playing samples with frame progress and a
final idle or finished sample. A comparable pair has the same nonzero rate and
the same reported expected frame count. A flat interval of at least one second
in playing phase makes the result incomplete because the same phase can report
a pause or a stall. The report shows shorter holds too. A valid trace prefix is
incomplete unless it already shows a failure. Malformed captures, observed
faults and nonzero missed deadlines fail. Missing optional metrics or stacks
appear as unavailable. Confirm the intended route, track completion, physical
controls and other manual checks separately using the
[unloaded bench routine](../verification/nano-bench.md).

Run the synthetic host fixtures from the repository root.

```sh
node --test scripts/qualify-report.test.mjs
```
