# Echo Nano HW 1.0.0 qualification on da80e99

December 29, 2026. One Nano, one backed-up microSD, empty jack and one USB Control client. The [first bench session](v060-nano.md) used older firmware. The observations below use the integrated private player.

## Build and install

The host suite and linked recovery tests passed. The first full build recorded one native desktop callback underrun. A standalone rerun passed. The second build reported zero underruns but missed the Pause silence deadline. Host load varied and causality is unknown. The third unchanged build passed all 18 checks with 23 matching artifact digests. Both Chromium runs had zero queue gaps and output underruns for WAV and FLAC. Low RX free was 5,652 bytes. The linked stack measurements were 112 bytes MSP and 6,464 bytes PSP.

The [offline checks](../deploy.md) included Loader verification and replay. Before writing, both original stock backups and the previous primary image matched their saved digests. Loader reported C262, 983,040 sectors and the expected USB transport. Both full slot preimages matched. After the primary write, its 11 MiB readback matched the candidate and the secondary matched stock. The first reset returned to Loader. A second reset booted OpenDAC Live with route 2, health flags 3, DAC ID 43 13 10 and no crash record.

## SD removal

The Nano credited 28,800, 48,000 and 67,680 frames during 44.1 kHz FLAC playback. The operator removed the card. NTV1 settled at phase 5, code 0xf1 and 1,605,600 frames. Underflow, cleanup and renderer detail were zero. PRF1 reported 351 µs maximum decoder poll, 8,980 µs maximum SD read, 100,136 µs minimum software reserve and zero misses. The card stayed out through the settings checks.

## Internal settings and restart

Both [offline backup tests](../development/0512-fat.md) passed. The following checks ran without a microSD card.

- Changed Timeout from 30 to 60 seconds and waited over three seconds. USB shutdown reached PWR1 stage 4 unblocked. The first observation window saw no reset. After a fresh release and requested four-second wheel hold, the operator saw Home. macOS saw a new USB device instance and 3.455 seconds uptime. Timeout was 60 seconds. Shutdown also occurred in this trial, so the idle write was not isolated.
- Restored 30 seconds, allowed the idle save, then disconnected USB. The operator shut down on battery and restarted to Home before reconnecting. Uptime was 5.353 seconds, with no crash and Timeout still 30 seconds. This was a functional restart. Rail collapse was not measured.
- Committed 60 seconds again and requested USB shutdown before the two-second idle save. From sending the edit confirmation to observing PWR1 stage 4 unblocked took 376 ms. The operator confirmed Home on the requested three-second wheel hold with USB connected. macOS observed disconnect and re-enumeration, uptime 2.198 seconds. Timeout was 60 seconds. Hold duration was operator controlled.
- Restored 30 seconds and entered USB File. Only Internal Storage mounted. The hidden 20-byte OPENDAC.CFG had the expected ODCFG001 header, valid FNV-1a checksum and payload 1, 15, 3, 2, 4, 0, 0, 15. Timeout index 2 selects 30 seconds. The host read the record and ejected the volume. USB Control returned automatically. No deliberate host writes or interrupted writes were tested.

## Digital power observations

BAT1 raw ADC readings were 1,002 while browsing and 965 during playback. At Home, a separate unplug and reconnect without reboot showed two USB edges. The operator saw the battery icon replace the USB icon and the USB icon return on reconnect. BAT1 retained a detached sample of 878 and reported 885 connected. After battery restart, one edge and a detached sample of 879 preceded a connected reading of 886. These observations do not establish voltage, current, battery capacity or analog output.

## Two Live Signal Tools runs

With the card out, the USB client started the 48 kHz sine tool twice. Each run included opposite tuning edits, pause, a one-second hold, resume and Back. The paused credit held at 67,200 and 66,720 frames respectively. Resume advanced to 101,280 and 100,800. Both stops reached phase 4 at 104,160 frames. The sampled statuses showed zero first fault, underflow, cleanup error and renderer detail. BAT1 raw was 972 during both runs. These digital samples establish restart and control response. They cannot establish silence or automatic remute at the output.

## Remount and 96 kHz advance

The source menu reported no card before the operator reinserted it. Files opened the SD library after reinsertion. A single USB client started the first 96 kHz FLAC and recorded the control acknowledgments separately from the playback reports. [Offline analysis](player-qualification.md#reproduce-offline) passed on 823 NTV1 observations with 812 advancing pairs. The last sample on the first track credited 18,348,480 of 18,350,080 frames. The next sample credited 1,280 of 23,322,880 frames on its successor. Back stopped at 280,640 frames. The session reported zero faults, DMA underflows, cleanup errors and missed deadlines. Decoder peak was 405 µs, completed SD read peak 10,370 µs and minimum software reserve 14,000 µs. Stack readings were 112 bytes MSP and 6,464 bytes PSP. The extrema were not synchronized and the transition was not captured on the wire.

## Exact 96 kHz end count

With Auto Advance temporarily off, USB Play started the same first track. The [standard capture](player-qualification.md) sampled for 198 seconds after playback started. All 1,269 NTV1 observations yielded a passing analysis with 1,173 advancing pairs. Phase 4 credited 18,350,080 of 18,350,080 frames with zero first fault, DMA underflow, cleanup error and renderer detail. PRF1 reported a 403 µs decoder peak, 10,370 µs SD peak, 11,000 µs minimum software reserve and zero misses. Stack readings were 112 and 6,464 bytes.

The mirrored settings showed Auto Advance restored to On and Timeout at 30 seconds. The final Home checksum matched the post-install Home checksum. Health flags remained 3, the crash record was empty and PWR1 was running and unblocked. Exact source credit does not prove independent clock accuracy or analog continuity.
