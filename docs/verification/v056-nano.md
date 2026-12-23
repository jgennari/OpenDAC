# Echo Nano v0.5.6 bench report

**Passed one unloaded digital playback run on 2026-12-23.** The USB-powered Nano HW 1.0.0 ran the private standard build of [v0.5.6](https://github.com/jgennari/OpenDAC/tree/v0.5.6) at `4ff26b2`. The jack stayed empty. USB Control provided inputs, status and the mirrored display.

[Bench routine](nano-bench.md) · [Low-reserve handoff](rollover.md#high-rate-playback-with-low-pcm-reserve) · [Deployment and recovery](../deploy.md)

| Check | Result | Evidence |
| --- | --- | --- |
| Install and boot | Pass | Both 11 MiB preimages matched the archived v0.5.5 primary and stock secondary. Full readbacks matched the new primary and unchanged secondary. Two Loader resets returned to Live, route 2, health flags 3, DAC ID `43 13 10`. |
| SD playback and advance | Pass | “Shadow Of A Man” reached phase 4 with 21,443,840 of 21,443,840 frames credited at 96 kHz. The next 96 kHz track started automatically. Back stopped it at 406,080 frames. |
| Music → Tools → Music | Pass | The 48 kHz sine changed pitch and volume and returned to 440 Hz and 15%. Two pause samples held at 1,081,920 frames. Resume advanced to 1,137,600 and Stop finished at 1,144,800. Music restarted on the same boot. |
| Mixed rates and controls | Pass | Next and Previous switched 96 → 44.1 → 96 kHz with increasing frame counts at each rate. Volume down and up, pause at 400,320, resume to 511,200 and Stop at 565,920 succeeded. |
| Final state | Pass | Playback stopped at Home with Player selected. The framebuffer matched boot. Health flags 3, no crash record, power running and unblocked. MSP/PSP peaks were 112/4,504 bytes. |

The v0.5.5 failure at 148.005 seconds reported fault 24 and detail 10. The repeat on v0.5.6 reported zero faults, underruns, cleanup errors and renderer errors. The maximum input transaction was 10,599 µs, compared with 10,918 µs on the failed run. Input timing varied, so this single pass cannot establish that starvation is eliminated.

In separate Virtual Nano runs, the public v0.5.5 player and the local and tagged v0.5.6 players all matched the decoded file sample for sample. The simulator did not reproduce the physical failure. The hardware observations are firmware counters. Physical wire continuity, analog output, battery cold boot and the four USB DAC error screens on the physical OLED remain unverified.
