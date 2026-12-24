# Digital battery observations

Run only the read-only test with one Nano in USB Control and other HID clients closed.

```sh
cargo test --locked --offline -p opendac-sim --test device_usb battery_observations -- --ignored --nocapture
```

The BAT1 feature request uses opcode 0x1d with zero payload. Reply byte 8 contains B-valid, GPIO2.3 and observation-valid in bits 0 through 2. Little-endian u32 counters at bytes 12 and 16 track completed samples and observed B-valid transitions. Bytes 20 and 32 start the latest and last detached sample records. Each contains validity and GPIO bytes, raw and factory-scaled u16 values, two reserved bytes and u32 age in milliseconds. History lasts until reboot. Reconnect without restarting to inspect the last detached reading. Compare ages and edge counts with the physical OLED during the [hardware checks](058-battery.md#hardware-checks). These readings cannot establish battery current, calibrated voltage or remaining capacity.

## HW 1.0.0 digital observations

On 2026-12-24 the unloaded Nano ran commit `ed6753b117`. The host suite, all 18 bundle checks, 23 artifact digests, offline Loader and replay checks passed. Both 11 MiB slots matched the saved preimages. After installation the primary matched the verified candidate and the secondary matched stock. USB Control reported DAC ID `43 13 10`, flags 3 and route 2. The jack was empty.

| USB connected | Raw ADC0 | Factory scale | Observation |
| --- | ---: | ---: | --- |
| Home | 1005–1006 | 4907–4912 | 12 read-only HID requests, sample counter 53 to 69 |
| Settings → Power | 1006 | 4912 | USB POWER, mirrored frame differs from the reference by zero pixels |
| Tools, 48 kHz sine running after startup | 969 | 4731 | Sampling continued through edits and volume changes |
| Paused | 975 | 4760 | 299,520 credited frames on both reads a second apart |
| Resumed, then stopped | 969 then 1006 | 4731 then 4912 | 335,040 frames after resume, phase 4 at 338,400 |

B-valid and GPIO2.3 were both high throughout these samples. The scale exceeded the factory table during USB operation and varied with load. Do not interpret these values as measured cell voltage. The running firmware showed USB power alone. No charging, termination or percentage inference was enabled.

All ten logged NTV1 observations from tone startup through Stop reported zero first fault, DMA underflow, cleanup error and renderer detail. Health flags and size proof stayed unchanged and uptime advanced. The crash record was empty, PWR1 was running and unblocked, and SD01 reported MSP/PSP watermarks of 112/4,616 bytes. This exercise used HID controls and the mirrored framebuffer. It did not qualify analog output, SD endurance or physical buttons.

## Automatic gauge on HW 1.0.0

The 2026-12-24 follow-up installed `cd281883e0` with the jack empty. Both slot preimages matched, the primary readback matched the candidate and the secondary stayed stock. Host checks, all 18 bundle checks, all 23 artifact digests and offline Loader and firmware replay passed. One earlier Chromium FLAC run reported a single destination underrun. Both browser passes on the unchanged retry reported success. The intermittent browser failure remains unexplained.

With USB attached, the live BAT1 reader passed. The Settings → Power mirror matched all 4,096 pixels of the FULL 100% reference. B-valid and GPIO2.3 were high with ADC0 at 1004 on that page. During a 48 kHz tone, counts were 968–969, rising to 975 while paused and 1006 after Stop. Credited frames held at 68,640 during pause, advanced to 104,640 after resume and ended at 107,520. No sampled first fault, underflow, cleanup error or renderer detail appeared. DAC ID, flags and crash status stayed healthy.

This confirms the [automatic display](058-gauge.md#factory-scale-and-percentage) under USB power. The threshold was exceeded throughout. No independent battery-current, capacity or unplugged readings were obtained in this run.
