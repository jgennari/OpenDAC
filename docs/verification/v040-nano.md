# Echo Nano v0.4.0 bench report

**Passed the unloaded digital playback routine.** On 2026-12-22, the USB-powered Echo Nano HW 1.0.0 ran the private 192 KiB player from [v0.4.0](https://github.com/jgennari/OpenDAC/tree/4b0fd579303447c5e709bf935674f80bf9325d15). The audio jack stayed empty. The operator used USB Control for input and inspected the mirrored framebuffer. The Nano finished at Home with Player selected and playback stopped.

[Repeat the routine](nano-bench.md) · [Deployment and recovery](../deploy.md)

| Check | Result | Evidence |
| --- | --- | --- |
| Install and boot | Pass | Both 11 MiB slots matched the previous records before installation. Full readback matched the new primary and unchanged stock secondary. The first reset returned to Loader. The second brought up OpenDAC Live with the 192 KiB proof and DAC ID `43 13 10`. |
| SD playback and automatic advance | Pass | “Here” credited 18,350,080 of 18,350,080 frames at 96 kHz before advancing to “Caroline”. Back stopped the second track at 584,640 frames. |
| Music → Live Signal Tools | Pass | The 48 kHz sine session continued through tuning and gain commands. Two paused reads held at 332,640 frames. Resume advanced to 409,440 and Stop finished at 411,360. |
| Tools → Music | Pass | “Malibu” reopened on the same boot. Previous and Next switched playback from 96 to 44.1 and back to 96 kHz. |
| Music controls | Pass | On restart, playback continued through volume down and up. Pause held at 570,240 frames. Resume advanced to 819,360 and Stop finished at 822,240. |
| Diagnostics and final state | Pass | The empty crash record stayed empty after clear and at the end. Power status reported Running with no block. The final Home framebuffer matched the initial one. |

All 143 logged [NTV1](../firmware/hardware-player-build.md) snapshots with a nonzero rate showed zero first fault, DMA underflows, cleanup error and renderer detail. The legacy `--device-dma` command returned an invalid reply on both builds. This player reports underflows through NTV1.

The physical SD01 stack watermarks were 112 bytes on MSP and 3,536 bytes on PSP. The [linked simulator replay](metrics.md) of the hardware profile reported the same values on its own workload. Neither run establishes a worst-case bound.

**Outside this run** were analog output and mute depth, physical controls and panel inspection, deliberate faults, reset retention, shutdown, battery operation and card removal. Keep the private artifacts and raw logs local. See the [electrical qualification plan](analog-evidence.md).
