# v0.7.0 host qualification

Run `./scripts/qualify.sh --help` from the repository root. Use the same player
revision for each comparison. Record the installed private firmware commit
separately from the checkout and the desktop player hash. Keep captures private.
Exclude device identifiers, filenames and mount paths from published results.

## Reproduction matrix

| Suite | Run on each host | Record |
| --- | --- | --- |
| `--device nano --suite usb-dac` | Enter DAC from Control, select the Echo Nano output, stream stereo PCM16 at 48 kHz, return to Control while streaming, then stop host playback | Start attempts, prefill, packet and frame counts, queue range, drift corrections, underruns, stop reason |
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

## Desktop verification on 2026-12-30

The [three-platform run](https://github.com/jgennari/OpenDAC/actions/runs/52750326567)
used the same player source as the installed private build `a9a4d7d`. The only
changes through `e6d8562` were to the host File probe, its tests and docs.
The macOS job was retried after the hosted runner did not acquire it.

| Runner | First signal (ms) | Play pause (ms) | Callback drift (ms) | Queue peak (frames) | Underruns |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linux x86-64 | 189.992 | 269.980 | +0.003 | 10,948 | 0 |
| Windows x86-64 | 259.963 | 270.041 | +0.105 | 10,948 | 0 |
| macOS arm64 | 184.544 | 260.148 | +14.347 | 10,901 | 0 |
| Local macOS arm64 verification | 179.252 | 254.457 | +18.592 | 10,901 | 0 |

All four 30-second intervals had 1,439,999 frames between the first and last
nonzero samples of the 1,440,000-frame fixture. Drift compares the first and
last callback times with the expected callback interval. These results cover
the [simulated native callback](../development/070-desktop.md).

Earlier local runs under load recorded 23 and 40 underruns. Requesting higher
worker priority gave inconsistent results and was discarded. The unchanged
worker passed as load eased. An earlier macOS CI run measured 303.926 ms for
Play pause, above the 300 ms limit. The retry measured 237.920 ms. These
passes do not guarantee latency under contention.

## Physical Nano on macOS

The 18 local checks passed on `a9a4d7d`. Both browser passes captured WAV and
FLAC with zero output underruns, missing frames or queue gaps. All 23 local
artifacts matched the manifest. Loader C262 and the 983,040-sector geometry
matched before changing the primary. Both 11 MiB preimages matched the expected
rollback and stock images. Full readback matched the private candidate and the
unchanged stock secondary. After two Loader resets, Home reported flags 3
and all fourteen DAC1 counters were zero.

The interval between the first observations of SD and internal storage
was 21.922 s on `deb193c` and 21.868 s on `a9a4d7d`. Both 16 MiB SD prefixes
and the 20-byte internal configuration matched the expected SHA-256 hashes.
The candidate read SD at 4.08 MiB/s. Its first 32 MiB write took 17.77 s
including sync. The ownership check stopped the trial after sync. A separate
read verified the exact temporary file against the generated hash before
removal. The very fast readback was consistent with caching. Both disks
were ejected. See the [FAT ownership fix](../development/070-fatinode.md).

### First DAC endurance attempt

The Mac selected the unique Echo Nano DAC HAL device, scheduled the first
buffer after 71.72 ms and rendered 92,640,000 frames over 1,930.004 s of
scheduled host output. The interface remained in DAC mode for the entire
stream. Control did not return within the two-minute window following the
stop prompt, so the capture is **incomplete**. The host clock alone cannot
verify queue depth, packet rate, drift corrections or underruns on the Nano.

A late DAC1 read at 2,971,252 ms uptime showed one route start and a normal
stream end. The Nano accepted 1,929,835 packets containing 92,632,080 stereo
frames. It supplied 92,631,240 frames to the output route, including 30 frames
of prefill silence. The remaining 1,929.817 nominal seconds had no recorded
underruns, invalid packets, overflows or faults. Queue depth ranged from
69 to 208 of 256 frames. Drift compensation removed 657 frames and inserted
none. This read preserves the digital evidence without changing the timed
result. See the [host procedure](../development/070-hostdac.md).

### USB File repeat

With host probe `e6d8562` and the same installed firmware, the SD mount appeared
10.776 s after the start prompt and internal storage at 32.872 s. The 22.096 s
difference excludes operator reaction time but includes host discovery latency.
The 16 MiB SD read averaged 4.09 MiB/s. The SD and internal fixture hashes
matched. The internal fixture was only 20 bytes, so the combined report was
**limited**. It establishes access and delayed detection, with no sustained
internal transfer measurement.

The SD write trial **passed**. Writing 32 MiB took 17.916 s including sync
(1.79 MiB/s). The full readback hash matched. Automatic cleanup succeeded,
the path was independently confirmed absent, and both disks ejected. The
18 ms readback was consistent with a host cache hit. These measurements do
not establish persistence after remount or raw USB bus throughput.

### Timing comparison and DAC repeat

At the nominal 48 kHz output rate the first visit averaged 1,000.009
accepted packets per output second. The host rendered 92,640,000 frames.
The Nano accepted 7,920 fewer frames than the host rendered. That difference
is equivalent to 165 ms and includes startup and shutdown boundaries. It
cannot identify individual dropped packets or time to audible output.
The Nano corrected about 7.1 frames per million output frames by removal.
The 30-frame prefill silence counts only time on the active output route.

The desktop runs above used local WAV playback with a simulated callback.
First signal took 179–260 ms including guest startup. The physical Mac
scheduled its first DAC buffer at 71.72 ms. Host scheduling precedes USB
and DAC processing, so these measurements cannot establish a difference in
audible latency. The desktop callback and the Nano both recorded zero
underruns in the reported intervals. The Nano queue peaked at 4.33 ms of
PCM versus roughly 228 ms in the desktop queue. The two paths have
different buffering requirements.

The second run verified the retained snapshot at 3,077,352 ms uptime
before the mode switch. The Mac scheduled its first buffer at 72.71 ms and
rendered all 92,640,000 frames over 1,930.005 s. Control remained absent
through the return deadline. This timed capture is also **incomplete**.
The [short exit check](#active-dac-exit-on-macos) tested the return separately.

The second late DAC1 read at 45,791,916 ms uptime showed one start, normal
stream end and zero errors, invalid packets, queue overflows or underruns.
The Nano accepted 1,929,737 packets and 92,627,376 stereo frames. Of
92,626,461 output frames, 30 were prefill silence. That leaves 1,929.717
nominal steady seconds. The average was 1,000.010 packets per nominal
output second. Queue depth stayed between 91 and 208 frames. Drift
compensation removed 689 frames and inserted none. Both visits exceed
30 minutes of nominal steady output. Neither timed report establishes
a prompt return to Control during active streaming.

### Active DAC exit on macOS

The first supervised exit on `a9a4d7d` returned Control 115.341 s after the
prompt, including operator time. The host was still streaming. DAC1 reported
one start, a normal exit and zero underruns, but 50 queue overflows. The
[linked replay](../development/070-exit.md) reproduced 43 overflows and
213 packets after mute. On `ac5e157` it recorded zero of each.

The first local verification of `ac5e157` saw two browser FLAC underruns.
An unchanged retry passed all 18 checks, including two WAV and two FLAC
captures with zero underruns, missing frames or queue gaps. All 23 artifact
checksums matched. Loader identity, geometry, backups and both full slot
images were verified before the primary write. Full readbacks matched the
new candidate and unchanged stock secondary. Home reported flags 3 with
all DAC1 counters clear. All ten [CI jobs](https://github.com/jgennari/OpenDAC/actions/runs/52878116587)
passed after retrying the macOS job for hosted runner availability.

The supervised exit on `ac5e157` **passed** on the same Mac. With the jack
empty and the 48 kHz stream still active, the operator tapped Play and
confirmed the USB menu returned. Control reappeared 40.542 s after the
prompt, including operator time, within the 120 s limit. The Mac lost the
DAC endpoint as expected. DAC1 showed one start, 56,109 accepted packets,
56.103 nominal steady seconds, 93–171 frames queued and a normal exit.
Invalid packets, queue overflows, underruns and firmware errors were all zero.

The qualifier marked this short capture **incomplete** solely because it
requires 1,800 steady seconds. The two endurance snapshots came from
`a9a4d7d`. No single capture verifies both endurance and prompt exit on
`ac5e157`. These checks cover digital behavior only.
