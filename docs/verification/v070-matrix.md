# v0.7.0 host qualification

Run `./scripts/qualify.sh --help` from the repository root. Use the same player
revision for each comparison. Record the installed private firmware commit
separately from the checkout and the desktop player hash. Keep captures private.
Exclude device identifiers, filenames and mount paths from published results.

## Reproduction matrix

| Suite | Run on each host | Record |
| --- | --- | --- |
| `--device nano --suite usb-dac` | Enter DAC from Control, select the Echo Nano output, stream stereo PCM16 at 48 kHz, stop and return to Control | Start attempts, prefill, packet and frame counts, queue range, drift corrections, underruns, stop reason |
| `--device nano --suite usb-file` | Start in Control, enter File, wait for SD and internal volumes, read known fixtures, eject both and wait for Control | Time to each mount, bytes, elapsed time, checksums, host caching, eject outcome |
| `--device desktop --suite playback` | Run the linked player through the native callback on macOS, Windows and Linux | Player hash, onset, duration, clock drift, queue peak, underruns, control response |

Run the DAC endurance test with the headphone jack empty. Start with a short
stream, then run 30 minutes continuously. Require bounded queue depth and zero
steady-state underruns. Exercise stop, restart, suspend, cable removal and
mode changes separately so intentional interruptions cannot mask a failed
endurance run. Capture each result before the next DAC visit. Record any
host switching its system output or resampling the source.

For File, keep the card backed up. A write trial requires separate approval
and an explicitly identified SD volume. Keep internal writes unbatched.
Check remount and data integrity after eject. Report cached filesystem speeds
separately from physical bus throughput. Never pull a card during a write.

## Evidence limits

Run `node --test scripts/qualify*.test.mjs` for the command tests. Use
`./scripts/build-dist.sh --verify` for the linked player and browser checks.
A CI runner can exercise desktop scheduling without proving physical USB
behavior. Firmware frame counts use the nominal sample rate. Compare those
counts with desktop frame counts over matching intervals. Distinguish
host submission, firmware consumption and measured output. Independent
wire timing and analog capture belong to v0.9.0. Keep the DAC output path
separate until physical pacing and queue behavior have been verified.

## Initial Mac observations

On an Apple Silicon Mac, the private `deb193c` build switched from USB
Control to Echo Nano DAC. The [streamer](../development/070-stream.md)
identified one matching USB device and one matching HAL output. It submitted
480,000 frames in 938 callbacks, with the first scheduled output 71.38 ms
after start and 10,000.024 ms of scheduled audio. This build predates DAC1.
The host observation cannot establish Nano reception or output continuity.

Both the Linux and macOS player builds with DAC1 passed the two linked
[DAC telemetry tests](../development/070-replay.md) and all 26 existing
Nano endurance tests on the Mac. The timeout case deliberately starves the
stream. It does not qualify continuous physical playback.
