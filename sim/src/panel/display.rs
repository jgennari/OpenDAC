use super::*;

// The shared UI exposes its packed 128 x 32 panel via Framebuffer::pixel.
// Round pitch to whole logical pixels to keep every pixel square, even at 1x.
const COLUMNS: usize = 128;
const ROWS: usize = 32;
const PITCH: usize = 2;
const X: usize = LEFT as usize + 606 - COLUMNS * PITCH / 2;
const Y: usize = TOP as usize + 138 - ROWS * PITCH / 2;
impl Canvas {
    pub(super) fn glass(&mut self) {
        self.rect([28.84, 4.84, 43.32, 13.32], 0.86, 0x353744, 0x878c99);
        self.rect([28.9, 4.9, 43.2, 13.2], 0.8, 0x090a0e, 0x101116);
        self.rect([29., 5., 43., 13.], 0.7, 0x63646a, 0x101115);
        self.gradient(
            &rounded([29.07, 5.08, 42.86, 12.84], 0.64),
            true,
            &[
                (0., 0x1b1b1e),
                (0.2, 0x18181b),
                (0.62, 0x111114),
                (1., 0x19191b),
            ],
        );
        // Static reflections live on the inactive surround. Stop the brighter
        // diagonal just before the emitter so black stays optically black.
        self.gradient(
            &polygon(&[(29.3, 5.3), (40.5, 5.3), (34.5, 17.7), (29.3, 17.7)]),
            false,
            &[(0., 0x27272a), (1., 0x1b1b1e)],
        );
        self.gradient(
            &polygon(&[(65., 5.3), (71.7, 5.3), (71.7, 17.7), (59., 17.7)]),
            false,
            &[(0., 0x1d1d20), (1., 0x18181b)],
        );
    }
    pub(super) fn oled(&mut self, frame: &Framebuffer) {
        let s = self.scale as usize;
        let pitch = PITCH * s;
        let left = match self.orientation {
            Orientation::WheelLeft => WIDTH as usize - X - COLUMNS * PITCH,
            Orientation::WheelRight => X,
        };
        let stride = self.image.width() as usize * 4;
        let data = self.image.data_mut();
        for y in 0..ROWS {
            for x in 0..COLUMNS {
                let start = (Y * s + y * pitch) * stride + (left * s + x * pitch) * 4;
                let lit = frame.pixel(x, y);
                let glow = !lit
                    && (frame.pixel(x.wrapping_sub(1), y)
                        || frame.pixel(x + 1, y)
                        || frame.pixel(x, y.wrapping_sub(1))
                        || frame.pixel(x, y + 1));
                for dy in 0..pitch {
                    let offset = start + dy * stride;
                    for (dx, p) in data[offset..offset + pitch * 4]
                        .chunks_exact_mut(4)
                        .enumerate()
                    {
                        let pixel = if lit {
                            if pitch >= 4 && (dx + 1 == pitch || dy + 1 == pitch) {
                                [176, 176, 176, 255]
                            } else {
                                [245, 245, 245, 255]
                            }
                        } else if glow {
                            [9, 9, 10, 255]
                        } else {
                            [5, 5, 6, 255]
                        };
                        p.copy_from_slice(&pixel);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendac::ui::Ui;

    #[test]
    fn every_native_pixel_survives_scaling() {
        let mut frame = Framebuffer::default();
        Ui::default().render(&mut frame);
        for scale in [1, 2, 3] {
            for (orientation, left) in [
                (Orientation::WheelLeft, 330),
                (Orientation::WheelRight, 534),
            ] {
                let mut canvas = Canvas::new(scale, orientation);
                canvas.oled(&frame);
                let s = scale as usize;
                let stride = canvas.image.width() as usize;
                for y in 0..ROWS * PITCH * s {
                    for x in 0..COLUMNS * PITCH * s {
                        let pixel = canvas.image.pixels()[(Y * s + y) * stride + left * s + x];
                        assert_eq!(
                            pixel.red() > 128,
                            frame.pixel(x / (PITCH * s), y / (PITCH * s))
                        );
                        assert_eq!(pixel.alpha(), 255);
                    }
                }
            }
        }
    }
}
