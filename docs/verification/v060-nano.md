# v0.6.0 qualification work on Echo Nano HW 1.0.0

December 29, 2026. The operator confirmed an empty jack and a backed-up card. One USB-powered Nano, one SD card and one HID client. The [previously installed private build](v0515-nano.md) came from `3823b6d`. The same RX224 layout proof, route 2, DAC ID and stopped frame count were observed at entry. The session did not re-read flash or install firmware. These results describe that bench build. Repeat on the integrated candidate before release.

## USB Stop and repeated starts

On the 96 kHz FLAC with 23,322,880 source frames, send Play from the selected row. Wait one second and check for active frame credit. Poll NTV1 25 more times with a 90 ms delay between exchanges. Require advancing frames and zero first fault, DMA underflow, cleanup error and renderer detail. Read PRF1, then time the Back request with a monotonic host clock. Poll immediately after acknowledgment through the first phase 4 reply. Check phase 4 once more after 400 ms, read PRF1 twice and request idle stack watermarks. Repeat without rebooting.

| Run | Back to acknowledgment (ms) | Back to observed phase 4 (ms) | Peak SD read (µs) |
| --- | ---: | ---: | ---: |
| 1 | 13.0 | 592.1 | 10,341 |
| 2 | 424.5 | 511.5 | 10,517 |
| 3 | 12.7 | 489.8 | 10,517 |
| 4 | 419.5 | 509.2 | 10,262 |
| 5 | 431.1 | 486.3 | 10,263 |

Median time to observe phase 4 was 509.2 ms. Runs 1 and 3 sampled phase 3 first. All five reached phase 4 with zero reported faults, underflows and missed deadlines. PRF1 returned 14,000 µs minimum software reserve and 394–396 µs maximum decoder poll. Idle MSP and PSP readings were 112 and 6,464 bytes on each run. The host was also compiling and running simulator checks. These intervals include host scheduling, HID exchange and shutdown. They do not measure physical button latency, time to silence, or a worst-case stack bound.

## Physical SD removal and same-boot recovery

During a fresh Play of the same 96 kHz source, the operator removed the card while the host sampled NTV1. The final active sample credited 845,280 frames. The next sample reported phase 5, removal code `0xf1` and 849,600 frames with zero DMA underflows, cleanup errors or renderer detail. The mirrored display showed **Card Removed** and **Stopped**. The device remained responsive over USB.

After reinsertion, Select returned to the source list. The SD root and Music folder opened successfully. The removal status still held at 849,600 frames before explicit Play. A different 44.1 kHz FLAC advanced from 40,320 to 164,160 frames across five samples. Back stopped at 198,240 frames with zero first fault, underflows, cleanup error and renderer detail. PRF1 returned 295 µs decoder peak, 8,983 µs SD peak, 109,569 µs minimum reserve and zero misses. No crash record appeared.

This verifies the observed stop, absence of spontaneous restart in the samples, remount and explicit recovery. USB sampling cannot establish the hardware mute instant or inspect every queue entry. The [linked replacement-card regression](../development/060-storage.md) checks simulated wire silence, retirement and absence of stale auto-advance independently.

## 44.1 kHz automatic advance after remount

A subsequent 202-second USB capture passed [offline analysis](player-qualification.md#reproduce-offline) with 902 advancing pairs and no flat intervals. With Auto Advance enabled, the last sample on the first track credited 8,571,360 of 8,572,005 frames. The next sample credited 795 of 7,262,976 frames on its successor. Both tracks reported 44.1 kHz. The capture did not sample the exact boundary or measure gapless output on the wire.

Back stopped the second track at 224,955 frames with zero fault, underflow, cleanup error or renderer detail. PRF1 reported 348 µs decoder peak, 8,981 µs SD peak, 100,136 µs minimum software reserve and zero missed deadlines. The final stack readings were 112 and 6,464 bytes. The Nano returned to Home with the same display checksum as the previous bench session, health flags 3 and no crash record.
