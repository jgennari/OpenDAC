# v0.5.15 digital playback on Echo Nano HW 1.0.0

December 29, 2026. One USB-powered Nano, one SD card, empty audio jack. The installed private candidate predates the release size optimizations. It was built from clean commit `3823b6d` and matched the full primary slot readback. The stock secondary matched its original backup. The device returned the RX224 proof, codec IRQ route 2 and DAC ID `43 13 10`.

The operator requested USB-driven playback. A single HID client sent controls on separate sequence numbers and logged the device replies with monotonic timestamps. The [qualification analyzer](../development/0515-report.md) processed those physical samples using offline replay. The standard [capture command](player-qualification.md) requires a person to operate the controls. Raw traces, control acknowledgments and slot readbacks remain private.

## 44.1 kHz SD FLAC

A 60-second run on “Hit the Wall” passed with 315 playback status samples. All 105 consecutive playing pairs advanced. Back at about 20 seconds stopped playback at 856,320 of 8,572,005 frames. Phase 4 reported zero first fault, DMA underflows, cleanup error and renderer detail. Power remained Running and unblocked with flags 3 and an empty crash report. The Nano reported MSP 0 and PSP 6,464 bytes. The MSP reading does not establish unused stack space.

| [PRF1 measurement](../development/0515-metrics.md) | Stopped run |
| --- | ---: |
| Longest decoder poll | 341 µs |
| Longest completed SD sector read | 8,980 µs |
| Minimum sampled software PCM | 100,136 µs |
| Terminal PCM deadline misses | 0 |

In the first trial, the Nano acknowledged Back at 50 seconds but was still playing when the 60-second window closed. A second Back stopped it. That capture was incomplete. A restart attempt read the previous terminal state before startup and the host stopped the attempt early. The successful run above waited for fresh playback. The wake check below reproduced this behavior.

## 96 kHz automatic advance

With Auto Advance on, “Here” reached 18,348,480 credited frames in the last USB sample before the expected track length changed. The next track advanced from 2,720 to 276,320 frames at the same rate. The 803-sample run passed the analyzer. Both Back commands were acknowledged. The first left the track playing, and the second reached phase 4. No input-to-Stop latency claim is made.

The session reported a maximum decoder poll of 403 µs, maximum completed SD sector read of 10,370 µs, minimum software PCM of 9,000 µs and zero terminal deadline misses. MSP and PSP reported 112 and 6,464 bytes respectively. The longest read exceeded the minimum sampled software reserve. The extrema may come from different points in playback, and the reserve excludes DMA and hardware buffers. These counters cannot establish positive timing margin or gapless output at the wire.

## Live Signal Tools

A 48 kHz sine session continued through paired tuning edits. The paused count held at 39,840 frames for one second, advanced to 63,840 on resume and stopped at 66,240. All six status observations had zero first fault, underflows, cleanup error and renderer detail. This was a digital check with the jack empty.

## Exact 96 kHz end count

With Auto Advance temporarily off, the Nano played “Here” again on the same boot. The standard USB capture began after USB Play and sampled 973 times over 202 seconds. It passed with phase 4, worker End and 18,350,080 of 18,350,080 frames credited. Fault, DMA underflow, cleanup and renderer detail remained zero. PRF1 returned the same four values as the automatic advance run. Auto Advance was restored to On and checked on the mirrored display.

## Controls and final state

On the same boot, Next and Previous switched tracks at 96 kHz. Paired volume inputs were followed by Pause at 192,960 frames. The count held for a second and advanced to 282,240 on resume. With the 30-second timeout, the OLED mirror was blank after 33 seconds of inactivity. Back restored the display while playback advanced from 3,506,400 to 3,647,520 frames. The next Back stopped at 3,654,720. In a separate restart, Next changed 96 to 44.1 kHz and Previous returned to 96 kHz. Stop ended at 116,640 frames. No first fault, underflows, cleanup error or renderer detail appeared on these samples.

The Nano finished stopped at Home with Player selected. The framebuffer checksum matched the post-install Home checksum. Flags remained 3, DAC ID was `43 13 10`, crash status was empty, power was Running and unblocked. Final MSP and PSP watermarks were 112 and 6,464 bytes. These are sampled digital observations for one board and card. Independent timing, forced deadline misses, wire continuity, battery operation and analog qualification remain open.
