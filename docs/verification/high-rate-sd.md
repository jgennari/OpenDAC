# High-rate SD playback on Echo Nano HW 1.0.0

## Baseline

With the audio jack empty and USB Control on codec IRQ route 2, the hardware build at `b9420fa` reported a rolling DMA starvation fault on 96 kHz FLAC playback. NTV1 phase 5, fault 24, render detail 10, one underflow and cleanup error 0 distinguish this failure from the earlier Live Tools mute lockout. The worker still reported Running at its last poll. The counters identify a missing DMA bank. They do not identify the card as the sole cause.

- “01. Here” originally failed after 1,067,040 frames (11.115 s) during unattended listening. A replay credited all 18,350,080 frames before auto-advance.
- “01 - Malibu” failed at 7,200 frames (75 ms) both after that transition and on a direct start. A 1% start ran for over 40 seconds. Raising the volume from 1% to 15% then produced the same failure at 4,135,680 frames. Codec detail `0x431828f5` records the transport fault during gain readback.

## Reproduction

Use the [private hardware build](../firmware/hardware-player-build.md#high-rate-sd-buffering) and follow the [bench procedure](../deploy.md). Keep the audio jack empty. Select the tracks in Files and capture NTV1 over USB Control. Compare credited and total frames, terminal phase, first fault, underflows, cleanup error and renderer detail. For final counts, turn Auto Advance off so the next session cannot overwrite the counters. Check automatic transitions separately. Word 10 measures the longest completed compressed read including foreground scheduling and FAT work. It does not measure raw card latency.

## Digital hardware results

On December 21, 2026, the private build at `6ffa584` ran on the same USB-powered Nano and card. Full Loader readbacks matched the new primary and unchanged stock secondary. Each 96 kHz track finished in phase 4 with zero playback faults, underflows, cleanup errors and renderer errors. During “Malibu” the volume was reduced from 15% to 1% and restored to 15% at 4,125,600 credited frames.

| Track | Credited frames | Expected frames | Longest input transaction |
| --- | ---: | ---: | ---: |
| 01. Here | 18,350,080 | 18,350,080 | 10.454 ms |
| 01 - Malibu | 23,322,880 | 23,322,880 | 7.104 ms |
| 07 - Anchor | 16,416,000 | 16,416,000 | 9.016 ms |

The host tests exercise delayed sectors, short reads, wraparound and source faults. Linked firmware tests check sample order, gain changes, restart and teardown. The local web checks used Chromium's virtual audio output with sample capture while the Mac was locked. These checks do not measure headphone output. One card cannot establish performance on every card. A sustained read rate below the track's consumption or a stall longer than the available reserve can still interrupt playback.

With Auto Advance restored, a repeat of “Here” credited all 18,350,080 frames and opened “Malibu” automatically. Back stopped “Malibu” after 1,962,720 credited frames (20.445 s). The transition and stop reported zero faults, underflows and cleanup errors.
