# USB DAC error screens for v0.5.6

Design target for the [USB DAC renderer](../../src/ui/display.rs). The supplied “USB DAC errors” sheet shows four examples. Choose the message from the known cause, the badge from the available code and the retry action from device capability. These decisions are independent. E03 and E12 are examples only.

| Example | Inverted badge | Main line | Guidance | Left footer |
| --- | --- | --- | --- | --- |
| Known cause and code | ERROR E03 | RATE UNSUPPORTED | SET HOST TO 48 KHZ | Blank |
| Cause only | ERROR | CONNECTION LOST | CHECK USB CABLE | Blank |
| Code only | ERROR E12 | AUDIO UNAVAILABLE | Blank | CLICK RETRY |
| Generic | ERROR | AUDIO UNAVAILABLE | Blank | Blank |

Always show HOLD TO EXIT on the right. Show CLICK RETRY and accept a retry click only when the device can retry. Clear stale hints, meters and volume graphics when entering or changing error states.

## Pixel reference

The supplied 1248 × 730 sheet uses 4 × 4 blocks per OLED pixel. Crop a 512 × 128 rectangle at each top-left origin below, then sample one pixel per block without smoothing. Coordinates start at zero. Exclude the rounded black surround, captions and page background.

| Screen | Sheet origin (x, y) |
| --- | --- |
| Known cause and code | (72, 232) |
| Cause only | (664, 232) |
| Code only | (72, 475) |
| Generic | (664, 475) |

Use these landmarks on the upright 128 × 32 monochrome display. Positions refer to visible pixels.

- USB DAC starts at (2, 0). Draw a one-pixel horizontal rule from x=37 at y=2. Leave four black columns before the white badge. The badge ends at x=127 and spans rows 0–6.
- The warning triangle starts at x=2, with its tip on row 9 and its base on row 22. Keep the exclamation mark black.
- Start the seven-pixel-high headline at x=24. With guidance, use y=9 for the headline and y=18 for the five-pixel-high guidance. Without guidance, center the headline vertically at y=12.
- Use y=26 for both footer labels. CLICK RETRY starts at x=2 and HOLD TO EXIT starts at x=72.

## Acceptance

Derive four independent reference frames from the supplied sheet. Compare every pixel of the rendered frames against them, including blank areas. Require zero differences in all four cases. Test retry enabled and disabled with the same code, hold-to-exit in every state, and transitions back to normal DAC playback. Record physical OLED checks separately from simulator comparisons.

## Renderer evidence

The four independent 512-byte frames are in `src/ui/display/reference/dac-error-*.mono`. The `usb_dac_errors_match_every_reference_pixel` test compares all 4096 pixels in each frame and requires zero differences. It also checks that disabling retry with the same E12 code removes only the left footer, and that returning to connected DAC playback restores the existing connected reference. This is a host framebuffer comparison; physical OLED output has not been checked here.

For v0.5.6, sampling the center of each 4 × 4 block at the origins above with a luminance threshold of 128 reproduced all four reference files exactly (row-major, MSB left). `cargo test -p opendac usb_dac` passed with zero differing pixels across 16,384 comparisons. The [linked simulator replay](../firmware/usb-modes.md#dac-error-recovery) passed timeout, retry, resumed digital playback and exit. These checks do not measure analog output.
