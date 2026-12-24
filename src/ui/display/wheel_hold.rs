use super::{Framebuffer, WIDTH, ink, measure};

const SEGMENTS: usize = 21;

/// Screen shown while the wheel is held or after an action is accepted.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum WheelStage {
    Sleep,
    Shutdown,
    Loader,
    PoweringOff,
    EnteringLoader,
}

/// Replace the OLED frame with a wheel-hold stage and up to 21 raised segments.
/// Accepted stages invert every pixel.
pub fn draw_wheel_hold(frame: &mut Framebuffer, stage: WheelStage, filled: u8) {
    draw_wheel_hold_serviced(frame, stage, filled, &mut || {});
}

/// Keep the active audio owner serviced while rasterizing the full panel.
pub fn draw_wheel_hold_serviced(
    frame: &mut Framebuffer,
    stage: WheelStage,
    filled: u8,
    service: &mut dyn FnMut(),
) {
    let accepted = matches!(stage, WheelStage::PoweringOff | WheelStage::EnteringLoader);
    let filled = if accepted { SEGMENTS as u8 } else { filled };
    frame.bytes.fill(0);
    let mut title = |frame: &mut Framebuffer, mut x, text: &[u8]| {
        for part in text.chunks(3) {
            service();
            x = ink(frame, x, 2, part, false, 2);
        }
    };
    match stage {
        WheelStage::Sleep => {
            frame.icon(3, 2, 15, &SLEEP);
            title(frame, 31, b"SLEEP");
        }
        WheelStage::Shutdown | WheelStage::PoweringOff => {
            frame.icon(3, 2, 15, &POWER);
            title(frame, 24, b"SHUT");
            title(frame, 78, b"DOWN");
        }
        WheelStage::Loader | WheelStage::EnteringLoader => {
            frame.icon(3, 2, 15, &UPLOAD);
            title(frame, 27, b"LOADER");
        }
    }

    let instruction: &[u8] = match stage {
        WheelStage::Sleep => b"HOLD FOR POWER OFF",
        WheelStage::Shutdown | WheelStage::Loader => b"RELEASE TO CANCEL",
        WheelStage::PoweringOff => b"POWERING OFF",
        WheelStage::EnteringLoader => b"ENTERING LOADER",
    };
    let mut x = (WIDTH - measure(instruction, false)) / 2;
    for part in instruction.chunks(4) {
        service();
        x = ink(frame, x, 18, part, false, 1);
    }
    service();

    for i in 0..SEGMENTS {
        let y = if i < usize::from(filled) { 28 } else { 31 };
        frame.fill(2 + 6 * i, y, 4, 32 - y, true);
    }

    if accepted {
        for byte in &mut frame.bytes {
            *byte = !*byte;
        }
    }
}

const SLEEP: [u16; 15] = [
    0b000000111000100,
    0b000011110001110,
    0b000111100000100,
    0b001111000000000,
    0b011110000000000,
    0b011110000000001,
    0b011110000000000,
    0b011110000000000,
    0b011111000000000,
    0b001111000000000,
    0b001111100000011,
    0b000111111000111,
    0b000011111111110,
    0b000001111111100,
    0b000000011111000,
];

const POWER: [u16; 15] = [
    0b000000110000000,
    0b000000110000000,
    0b000000110000000,
    0b001100110001100,
    0b011000110000110,
    0b110000110000011,
    0b110000110000011,
    0b110000000000011,
    0b110000000000011,
    0b110000000000011,
    0b011000000000110,
    0b001100000001100,
    0b000111111111000,
    0b000001111100000,
    0b000000000000000,
];

const UPLOAD: [u16; 15] = [
    0b000000110000000,
    0b000001111000000,
    0b000011111100000,
    0b000111111110000,
    0b001100110011000,
    0b011000110001100,
    0b000000110000000,
    0b000000110000000,
    0b000000110000000,
    0b000000110000000,
    0b110000000000011,
    0b110000000000011,
    0b111111111111111,
    0b111111111111111,
    0b000000000000000,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_segments_have_exact_pixel_geometry() {
        let mut frame = Framebuffer::hello();
        for filled in [0, 10, 20, 21, u8::MAX, 0] {
            draw_wheel_hold(&mut frame, WheelStage::Sleep, filled);
            for y in 25..32 {
                for x in 0..WIDTH {
                    let segment = x.checked_sub(2).filter(|&offset| offset % 6 < 4);
                    let lit = segment.is_some_and(|offset| {
                        offset / 6 < 21 && (y == 31 || (y >= 28 && offset / 6 < filled.into()))
                    });
                    assert_eq!(frame.pixel(x, y), lit, "filled={filled} ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn stage_art_has_positioned_titles_centered_instructions_and_expected_polarity() {
        use WheelStage::*;
        let mut frame = Framebuffer::hello();
        for (stage, titles, instruction, inverted) in [
            (
                Sleep,
                &[(31, &b"SLEEP"[..])][..],
                &b"HOLD FOR POWER OFF"[..],
                false,
            ),
            (
                Shutdown,
                &[(24, &b"SHUT"[..]), (78, &b"DOWN"[..])][..],
                &b"RELEASE TO CANCEL"[..],
                false,
            ),
            (
                Loader,
                &[(27, &b"LOADER"[..])][..],
                &b"RELEASE TO CANCEL"[..],
                false,
            ),
            (
                PoweringOff,
                &[(24, &b"SHUT"[..]), (78, &b"DOWN"[..])][..],
                &b"POWERING OFF"[..],
                true,
            ),
            (
                EnteringLoader,
                &[(27, &b"LOADER"[..])][..],
                &b"ENTERING LOADER"[..],
                true,
            ),
        ] {
            draw_wheel_hold(&mut frame, stage, 10);
            let mut expected = Framebuffer::default();
            for &(x, title) in titles {
                ink(&mut expected, x, 2, title, false, 2);
            }
            let width = measure(instruction, false);
            ink(&mut expected, (128 - width) / 2, 18, instruction, false, 1);

            let mut icon_pixels = 0;
            for y in 0..32 {
                for x in 0..WIDTH {
                    let lit = if inverted {
                        !frame.pixel(x, y)
                    } else {
                        frame.pixel(x, y)
                    };
                    if (3..18).contains(&x) && (2..17).contains(&y) {
                        icon_pixels += usize::from(lit);
                        continue;
                    }
                    let expected_lit = if y >= 28 {
                        (2..126).contains(&x) && (x - 2) % 6 < 4 && (y == 31 || inverted || x < 62)
                    } else {
                        expected.pixel(x, y)
                    };
                    assert_eq!(lit, expected_lit, "{stage:?} ({x}, {y})");
                }
            }
            assert!(icon_pixels > 20, "{stage:?}");
        }
    }
}
