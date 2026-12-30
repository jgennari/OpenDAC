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

For the repeat, the operator unplugged USB at 22:17:53, started the sine manually and used a wheel hold to stop before reconnecting at 22:20:30. The host observed 6,714,240 credited frames (139.88 seconds at 48 kHz) and 14,288 submissions, phase 4 with no fault, underflow or cleanup error. The operator read WHEEL PITCH and ROCKER VOL. The [Sine Tone renderer](../../src/ui/display.rs) uses the icon beside the frequency for transport state. Both playing and paused use the same footer. The earlier short counts remain unexplained. Timeout was restored to 30 seconds and CFG1 reached four idle saves, zero forced.

## Catalog and mixed-rate playback

[CAT1](../development/060-catproof.md) returned zeros before mounting and ownership 1 with 831 tracks after inserting the SD. The completion flag advanced from zero to one. The first host script expected ownership even while closing the stream and stopped collecting at the rate change. A subsequent status read showed exact EOF. Two further complete captures polled CAT1, NTV1 and the OLED throughout the four-file album. Both showed three 48 kHz starts of 96,000 frames each followed by 44.1 kHz playback to 88,200 of 88,200 frames. In 44 and 45 paired samples respectively, only closing-phase observations showed an unmounted catalog. Mounted observations showed ownership 1 and all 831 tracks. Both terminal reports were fault-free, with no misses or underflows. MSP and PSP were 112 and 6,520 bytes. The ownership flag compares the actual mounted pointer with the linker reservation. The [simulator](../development/060-core.md) separately checks guard words.

## Protected File recovery on 6ab93a0

After arming [IRD1 0x80](../development/060-fileloss.md), macOS reported a 480 Mb/s link and both media and both volumes read-only. The first 69 uncached 8 MiB reads matched. The operator removed the card during the next read. The internal settings read completed in 58 ms and contained the original timeout, volume and Auto Advance values. Internal Storage ejected normally. Both driver write counts stayed zero. The SD read returned Resource busy at 303.65 seconds, 171.73 seconds after the last successful comparison. macOS recorded 44 SD read errors. StorageKit dissented from eject. While unplugged the Nano still showed Eject on host. Both disks disappeared from the Mac. The first linked recovery regression passed but did not reproduce this hardware behavior.

The operator restarted with the wheel and reinserted the card. At 1.928 seconds uptime the Nano showed Home with flags 3. CAT1 read zero before mount and then reported the same 831 retained tracks. An OLED page request timed out in the first post-restart album capture. The next query showed exact final EOF and no playback fault. A complete repeat captured all four starts and 47 paired observations. Final status showed 88,200 frames at 44.1 kHz with no reported misses, faults or underflows. The stack query reported zero for MSP on that boot, which supplies no usable MSP measurement.
