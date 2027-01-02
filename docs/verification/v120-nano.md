# v1.2.0 dynamic Signal Tools bench record

On 2027-01-02 one USB-powered Echo Nano HW 1.0.0 with an empty audio
jack ran the [integrated player](../development/120-dynamic.md) from
clean commit `17156f27018ba50d1a862ab5b6f55b149113ecf1`.
The SHA-256 of the standard 11 MiB primary was
`b77d18a36fddea054d49e59cad7b78465edf758f2653976228fa5222ea11e7c8`.
Keep the exact manifest, ELF, private replay receipts, rollback pair and
physical reads with the bench archive. Later documentation commits do
not identify the installed build.

## Installation and recovery evidence

The C262 Loader reported 983,040 sectors. Two full reads of both slots
matched the [v1.1.0 primary](v110-nano.md) and original stock secondary.
We wrote the primary with the header last and verified both slots.
The first reset returned to Loader. A second full post-write comparison
passed and the next reset reached USB Control. The new OVL1 diagnostic
responded, health flags were 3 and the crash record was empty.
No stock slot writes, interrupted writes, rollback flash or battery
cold boot were attempted. Follow [deployment](../deploy.md) and
[recovery](../recovery.md) before repeating this work.

## Physical digital evidence

Using one HID client at a time, select Tools, Sine Tone, Play at 440 Hz.
Read OVL1 during playback, pause, resume, stop and confirm inactive.
Back out to the list and play Sweep, Linear to EOF. Return to Sine Tone
and repeat. Compare OVL1 against the paired store in the actual slot.

| Order | Family | Bytes | CRC32 | Load and init ticks | Nominal ms |
| --- | --- | ---: | --- | ---: | ---: |
| 1 | Sustained | 5,366 | 810d627e | 2,104,091 | 43.835 |
| 2 | Finite | 5,258 | 2089eedd | 2,095,209 | 43.650 |
| 3 | Sustained | 5,366 | 810d627e | 2,104,208 | 43.838 |

All three identities matched. Active was 1 while running and 0 after
retirement. Neither pause replaced its module. Both sine sessions
resumed and stopped. The linear sweep credited 480,000 of 480,000 frames
at 48 kHz. No load errors, first faults, underflows or cleanup errors
were reported. Ticks span entry to return of init including storage and
validation, modulo the 24-bit timer at 48 MHz. These three observations
do not establish a worst-case deadline. Telemetry identifies the checked
module. Direct SRAM comparisons and scrub checks were simulator tests.

The following [qualification](player-qualification.md) runs used separate
60-second windows. SD captures used a single USB client to sample and
drive Select and Back, with offline analysis of the physical replies.
The second sweep used the standard physical qualifier immediately after
starting playback and closing the input client.

| Run | Result | Advancing pairs | Observations |
| --- | --- | ---: | --- |
| SD after Tools | Pass | 247 | 44.1 kHz, 2,124,000 frames before manual stop |
| Linear sweep after SD | Pass | 36 | 480,000 frames, phase 4 at EOF |
| Mixed SD after sweep | Pass | 273 | 96 kHz followed by two 44.1 kHz tracks, manual stop |

Both SD reports ended with two active wet EQ sections at 44.1 kHz.
They showed zero underflows, clips and missed deadlines. Minimum ready
audio was 52,244 and 96,507 µs respectively. Maximum observed stack use
across the runs was 112 B MSP, 7,216 B PSP and 3,328 B CAL. These leave
3,984, 976 and 4,864 B respectively. The last EQ snapshot cannot prove
96 kHz EQ activity. Automatic advance does not measure analog gaplessness.
The Nano was left idle on Player at Home with an empty crash record.
Physical buttons, loaded analog output, USB File and DAC on this build,
ten-section EQ stress and recovery from early crashes remain unqualified.

## Host and browser evidence

The host suite passed. All 18 distribution checks passed using Playwright
1.62.1's Chromium headless shell 151.0.7922.34 via WEB_SMOKE_CHROME,
including both browser launches. All 27 artifact digests matched.
The shipped ZIP member, player.bin and private candidate were identical.
The linked player test also passed against player.bin. A changed module
sector after startup caused silent rejection and erasure, and restoring it
allowed a clean retry. Standalone SIG1 PCM comparisons and both simulated
card models passed. No corrupted executable was placed on hardware.

**Open browser issue.** Installed Chrome 159.0.8154.113 on this Mac
passed one 30-second FLAC run but two other runs recorded a single
queue underrun each (120 and 114.7 ms). Both Chromium 151 runs had zero
underruns. The cause remains unresolved. Preserve the duration and zero
underrun requirements and repeat on the affected browser before claiming
reliable real-time playback there.
