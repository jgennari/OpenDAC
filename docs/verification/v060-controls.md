# Integrated Nano controls and recovery qualification

December 29, 2026. HW 1.0.0, private primary image from clean commit `6ab93a0`, macOS, one backed-up SD card and an empty jack. The [preceding hardware trials](v060-matrix.md) used `da80e99`. No analog measurements were made.

## Candidate and installation

The host suite passed. The new display replay reproduced a partial 440/441 Hz frame on the old player. Faster foreground polling alone missed a simulated turn during generation and exceeded the FLAC rocker deadline in the combined replay. The [revised capture path](../development/060-capture.md) samples during live audio generation and retains the original music polling interval. All 36 simulated turns across nine timings passed on the feature branch. The [panel](../development/060-tearing.md), wheel, FLAC navigation, catalog, settings and read-only File regressions also passed on the integrated ELF.

All 18 distribution checks passed, including the private Loader and replay checks. All 23 digests matched. Low RX had 4,328 bytes free against a 4,096-byte minimum. The native desktop callback test reported zero underruns over 30 seconds. Both Chromium passes reported zero queue gaps and output underruns for WAV and FLAC.

Both stock backups, the rollback image and replay receipt matched. Loader reported C262 and 983,040 sectors with the expected USB interface. The full 11 MiB primary and secondary preimages matched before the write. The new primary matched the entire candidate on readback. The secondary remained identical to stock. The first reset returned to Loader, the second to Home. Live reported health flags 3, DAC ID 43 13 10, route 2, 2.731 seconds uptime and no crash.

## Idle settings

With SD absent the [CFG1 counters](../development/060-idleproof.md) started at zero. After changing Timeout from 30 to 60 seconds the first poll still showed zero. At 2.37 seconds the host saw one idle save and zero forced saves. Restoring 30 seconds produced a second idle save at 2.42 seconds. No shutdown or USB mode change occurred. These are host observation intervals, not exact write latencies. The operator test then used Always On temporarily to keep the display awake.

## Sine Tone

The operator reported no tearing and one response per wheel click while adjusting frequency on battery. The USB mirror showed 454 Hz on return. That test had an 18-second disconnect and included physical pause and resume. It ended at phase 4 with 50,880 credited frames and 1,405 submissions. A second unplug from 22:11:25 to 22:13:05 started at 440 Hz. The operator reported Playing before reconnect. Phase 4 showed 361,920 frames (7.54 s) and 9,164 submissions, no underflow, playback fault or cleanup error. DMA arms can include silent blocks. These counters alone do not establish sustained source playback.

With USB connected, the host sampled status 78 times with periodic OLED reads. Back ended that run at 4,283,040 frames (89.23 s) and 8,988 submissions. A second run changed 440 Hz by nine steps forward and back, paused, resumed and repeated with five steps. The count held at 312,960 during pause and advanced to 356,640 after resume. Back stopped at 493,920 frames. Both ended without fault, underflow or cleanup error. MSP and PSP were 112 and 4,568 bytes. Fade shape and sample continuity are covered by [linked Live tests](../development/060-capture.md). No analog signal was recorded.
