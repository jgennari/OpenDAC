# Nano USB DAC host qualification

Build the native HID CLI from this checkout on macOS, Windows, or Linux. The script uses the debug binary under `target` or `CARGO_TARGET_DIR`. Linux requires permission to open the Control HID interface. Use Node.js 20 or newer.

```sh
cargo build --offline --locked -p opendac-sim
node scripts/qualify-usb-dac.mjs --device nano --suite usb-dac --label 'installed firmware build or commit'
```

Use one Nano, leave its analog output jack empty, connect it in USB Control, and close other HID clients. Keep the Nano powered and connected throughout the run. Record the installed firmware in `--label` and confirm it supports DAC1. The label is an operator assertion. Without `--label`, the report records an unspecified firmware label.

1. Wait for the script to verify Control and read the baseline. Switch the Nano to USB DAC manually, select it as the host output, and start uninterrupted 48 kHz stereo PCM playback using a source long enough for the run.
2. Keep playback running while the script polls for the Control interface. Its return prompt follows the configured duration plus 10 seconds from the first observed absence. If setup took longer than 10 seconds, allow enough extra playback to meet the steady-duration target before returning, within two minutes of the prompt.
3. At the prompt, return the Nano to USB Control manually while playback is still running, then stop host playback. Leave the Nano in Control until the script reports the result. Ctrl+C aborts acquisition and writes an incomplete report.

`--seconds N` accepts 1–3600 and defaults to 1800. Clean shorter captures are useful for checking the procedure. A pass requires at least 1800 nominal steady seconds and at least the requested duration. Use `--out DIR` for a new report directory. Otherwise the script creates a fresh directory under `target/qualification`. Keep the directory private. It contains the host name, operator label, and telemetry. Reports request owner-only permissions on POSIX. On Windows, use a directory with private ACLs.

`--device-dac` checks the unique Control USB identity and diagnostic reply before issuing the zero-padded DAC1 query. It validates the report ID, reply opcode, sequence and DAC1 tag. `--device-dac --presence` only enumerates matching Control interfaces. The script bounds native invocations and treats enumeration errors, ambiguous devices, poll gaps and missing transitions as incomplete. The qualifier sends only read queries and leaves USB mode, playback, volume and routing to the operator.

Both snapshots, monotonic Control observations, the stop prompt time and the original host metadata are stored in `report.json`. Replay recomputes the outcome from those fields and writes a fresh JSON and Markdown report. It uses the original host identity and label without opening USB.

```sh
node scripts/qualify-usb-dac.mjs --replay PATH/TO/report.json --out target/qualification/usb-dac-replay
node --test scripts/qualify-usb-dac.test.mjs
cargo test --offline --locked -p opendac-sim --bin opendac-sim dac_snapshot
```

Exit status `0` means pass. Status `1` means fail, incomplete or a report error. Status `2` means invalid CLI arguments. The DAC1 response format is documented in the firmware branch's `docs/development/070-dac.md`.

## Digital acceptance and limits

A pass requires a changed, nonzero DAC1 snapshot, compatible Control uptime, one route start, a normal exit or USB stream end, no firmware errors, malformed packets, queue overflow events or underruns, and a queue maximum between the 144-frame startup threshold and 256-frame capacity. The average accepted packet rate must fall within 950–1050 Hz around the nominal 1 kHz endpoint interval. This is a qualification screening range for an aggregate, which includes packets received during route startup. The report includes minimum and maximum queue depth, nominal prefill and output time, and drift insertions and removals. Nominal steady time subtracts reported prefill silence from output frames at 48,000 frames per second. Host absence and time spent waiting for setup do not count toward the steady target.

Control polling observes sampled HID absence. It cannot identify the intervening USB personality or detect transitions between polls. A changed snapshot, a plausible duration and compatible device uptime screen for stale or reset evidence. DAC1 has no unique visit ID or unit ID, so supervising one connected Nano is part of the procedure. A reboot or uptime wrap that makes uptime evidence inconsistent requires a fresh run. A replay checks the supplied evidence and does not authenticate who captured it.

DAC1 measures the [USB DAC digital path](../firmware/usb-modes.md). It reports queue overflow events rather than the number of discarded frames or packets. Losses before delivery to the queue, instantaneous packet pacing, actual sample-clock frequency, and analog output are unmeasured. Run separately on each intended host. The targeted tests use simulated reports and make no physical measurements.
