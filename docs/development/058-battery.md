# Echo Nano battery and charging display

[Roadmap](../history/roadmap.md#v058--battery-and-charging-on-the-echo-nano) · [Stock power trace](../firmware/power.md#battery-usb-and-power-hold) · [Historical low-battery replay](../firmware/power.md#battery-replay-result)

## Factory gauge

The [installed 1.6.0 backup](../recovery.md#bench-observation-on-the-owners-unit) matched the recorded SHA-256. M0+0x13f98 reads SARADC channel 0 and stores `floor(raw × 5000 / 1024)` at 0x0300d154. The scale suggests millivolts. The following little-endian u16 values are firmware evidence, pending electrical calibration.

| Path | Slot offset | Five thresholds in ascending order |
| --- | --- | --- |
| Battery | 0x2ce48 | 3450, 3570, 3718, 3802, 4020 |
| Charging | 0x2ce52 | 3450, 3856, 3920, 4050, 4200 |

- On battery, M0+0x14032 uses a 20-unit band and 16-count filters. Leaving charging reseeds the level at +0x13ec8 and selects level 4 above 4020. The separate low event trips on the 21st consecutive sample below 3450 with the latch clear. Test raw 706 and 707, recovery, and interrupted runs. The design’s 10% example does not define this threshold.
- USB B-valid is bit 1 of 0x500100e8. [FiiO lists three UAC charging modes](https://www.fiio.com/ECHONANO_parameters). Treat B-valid alone as USB power. Under flag 0x24 the stock gauge animates and uses the second table on wrap (+0x13f28). A displayed bar count during animation cannot establish state of charge.
- The timed check at +0x13d96 latches full at 0x0300d028 when GPIO2.3 is high **or** the scaled reading exceeds 4200. The full path sets level 4. Test each condition separately and clear stale status on unplug. The electrical role of GPIO0.19 remains unknown. Leave charger control, pin configuration and power hold unchanged.

## Pixel verification

The supplied 1248 × 1160 PNG has SHA-256 `d6ae302f0ee5952cffe9ff7cac1c5bb8bbe7c1d27dde39bbe98b309525398af6`. Each origin below is the top-left pixel of a 512 × 128 crop, measured from zero. Sample the center of each 4 × 4 cell, pack white as 1 in row order, MSB first, 16 bytes per row. Expanding the eight 512-byte fixtures reproduced every RGB pixel in the crops with zero differences. This verifies the references only.

| Design and fixed state | Origin | Lit pixels | Reference |
| --- | --- | ---: | --- |
| Home, Player selected | 72, 220 | 688 | [Home](../../src/ui/display/reference/battery-home.mono) |
| Library, Late Trains 03/12, After the Last Ferry selected | 664, 220 | 1461 | [Library](../../src/ui/display/reference/battery-library.mono) |
| Now Playing, Midnight Train, Joy Bell, meters | 72, 455 | 813 | [Playing](../../src/ui/display/reference/battery-playing.mono) |
| Low battery, warning replaces artist and meters, 10% | 664, 455 | 774 | [Low](../../src/ui/display/reference/battery-low.mono) |
| USB power only, plug | 72, 690 | 635 | [USB](../../src/ui/display/reference/battery-usb.mono) |
| Charging, partial fill and bolt, 68% | 664, 690 | 1075 | [Charging](../../src/ui/display/reference/battery-charging.mono) |
| Full, check mark, 100% | 72, 925 | 1157 | [Full](../../src/ui/display/reference/battery-full.mono) |
| Browsing while charging, Home with bolt | 664, 925 | 695 | [Browsing](../../src/ui/display/reference/battery-browsing.mono) |

Add eight cases to the [display parity suite](../../src/ui/display/parity.rs) using the [USB DAC precedent](055-ui.md#host-ui-verification). Freeze animation, scrolling, meter peaks and playback at 1:05 of 3:32, FLAC 16. Inject calibrated sample values for the percentage frames. Render through the real UI and compare all 512 bytes per case, including blank regions. Require zero XOR bits across all 4,096 pixels per frame. Run `cargo test --offline --locked -p opendac ui::` and record each result. Keep the source fixtures independent of renderer output.

Also test missing calibration, stale ADC, USB without confirmed charging, unplug while full and recovery from low. Suppress stale numbers and clear obsolete icons without losing the current selection or playback position.

## Hardware checks

1. Schedule channel 0 between [rocker conversions](../../board/src/bin/player/device.rs) with one ADC owner and bounded work. Log raw counts, sample age, scaled value, B-valid and available GPIO2.3 observations. Compare battery-only, USB attach, sustained USB and detach. Check controls, audio underruns and the physical OLED separately from host pixels.
2. Compare readings with independent voltage and battery current measurements under idle and playback loads. USB input includes system consumption. Record evidence for active charging and termination separately. Compare the [provisional indications](058-gauge.md#factory-scale-and-percentage) against those measurements.
3. Validate a percentage curve against remaining usable capacity over repeated matched runs with qualified low-battery protection. Keep percentages hidden until validated. Follow the [runtime protocol](../history/power-bench.md) for workload controls. Shutdown and endurance qualification remain later roadmap work.
