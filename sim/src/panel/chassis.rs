use super::*;

impl Canvas {
    pub(super) fn chassis(&mut self) {
        let outline = polygon(&[
            (0., 3.),
            (1.05, 0.24),
            (1.32, 0.),
            (80.65, 0.),
            (81., 0.15),
            (83.88, 3.75),
            (84., 4.14),
            (84., 18.86),
            (83.88, 19.25),
            (81., 22.85),
            (80.65, 23.),
            (1.32, 23.),
            (1.05, 22.76),
            (0., 20.),
        ]);
        self.gradient(
            &outline,
            false,
            &[
                (0., 0x9398a3),
                (0.13, 0x414451),
                (0.83, 0x1b1d25),
                (1., 0x101116),
            ],
        );
        // Longitudinal facets. The end cap has a slight return at both ends.
        self.gradient(
            &polygon(&[(0.12, 3.1), (1.25, 0.14), (76., 0.14), (75.1, 3.1)]),
            false,
            &[
                (0., 0x494c58),
                (0.045, 0x999fac),
                (0.12, 0x868b98),
                (0.76, 0x737886),
                (0.95, 0x676c79),
                (1., 0xb3bac7),
            ],
        );
        self.gradient(
            &polygon(&[(0.12, 19.9), (75.1, 19.9), (76., 22.86), (1.25, 22.86)]),
            false,
            &[
                (0., 0x1b1c24),
                (0.06, 0x323541),
                (0.57, 0x2a2d38),
                (0.91, 0x22242e),
                (0.97, 0x464956),
                (1., 0x292a32),
            ],
        );
        let face = rounded([0.12, 3.1, 75.2, 16.8], 0.08);
        self.gradient(
            &face,
            true,
            &[
                (0., 0x636775),
                (0.002, 0x535663),
                (0.04, 0x565a67),
                (0.25, 0x606471),
                (0.6, 0x555865),
                (0.95, 0x4b4e5b),
                (1., 0x414451),
            ],
        );
        self.line((0.15, 3.09), (74.9, 3.09), 0.105, 0xa0a5b3);
        self.line((0.15, 19.85), (74.9, 19.85), 0.085, 0x787e8c);
        self.line((0.09, 3.), (0.09, 20.), 0.085, 0x888d9b);
        self.housing();
        for x in [3., 74.] {
            for (a, b, light) in [
                (0.15, 3.08, 0x979caa),
                (3.08, 19.9, 0x717582),
                (19.9, 22.82, 0x444653),
            ] {
                self.line((x + 0.086, a), (x + 0.086, b), 0.085, light);
            }
            self.line((x, 0.06), (x, 22.94), 0.105, 0x101116);
        }
        // Spindle visible in the clearance either side of the red shoulders.
        self.gradient(
            &rounded([75.78, 6., 6.6, 11.], 0.16),
            false,
            &[
                (0., 0x0b0c10),
                (0.18, 0x23232b),
                (0.3, 0x36343c),
                (0.48, 0x16151a),
                (1., 0x060609),
            ],
        );
        self.grain();
    }

    fn housing(&mut self) {
        // Milled guard with a continuous folded lip around the deep wheel well.
        let guard = polygon(&[
            (74.18, 3.1),
            (75.4, 2.5),
            (76.05, 0.13),
            (80.65, 0.13),
            (80.92, 0.27),
            (83.76, 3.84),
            (83.87, 4.16),
            (83.87, 18.84),
            (83.76, 19.16),
            (80.92, 22.73),
            (80.65, 22.87),
            (76.05, 22.87),
            (75.4, 20.5),
            (74.18, 19.9),
        ]);
        self.gradient(
            &guard,
            false,
            &[
                (0., 0x8e93a1),
                (0.04, 0x696d7b),
                (0.11, 0x565a68),
                (0.18, 0x505361),
                (0.76, 0x414451),
                (0.91, 0x363945),
                (0.98, 0x30333d),
                (1., 0x555967),
            ],
        );
        self.gradient(
            &polygon(&[
                (74.15, 3.07),
                (75.15, 2.56),
                (76., 1.7),
                (76., 21.3),
                (75.15, 20.44),
                (74.15, 19.93),
            ]),
            true,
            &[
                (0., 0x4c505e),
                (0.23, 0x303340),
                (0.74, 0x14151d),
                (1., 0x0d0e13),
            ],
        );
        self.line((81., 0.46), (83.66, 3.86), 0.11, 0x969baa);
        self.line((83.77, 4.15), (83.77, 18.85), 0.08, 0x777b89);
        let opening = |d: f32| {
            let mut p = PathBuilder::new();
            p.move_to(75.75 + d, 3.);
            p.quad_to(75.75 + d, 1.52 + d, 77.1, 1.52 + d);
            p.line_to(79.65, 1.52 + d);
            p.quad_to(80.25, 1.52 + d, 80.64, 2.07 + d);
            p.line_to(82.28 - d, 4.24 + d);
            p.quad_to(82.52 - d, 4.58 + d, 82.52 - d, 5.);
            p.line_to(82.52 - d, 18.);
            p.quad_to(82.52 - d, 18.42 - d, 82.28 - d, 18.76 - d);
            p.line_to(80.64, 20.93 - d);
            p.quad_to(80.25, 21.48 - d, 79.65, 21.48 - d);
            p.line_to(77.1, 21.48 - d);
            p.quad_to(75.75 + d, 21.48 - d, 75.75 + d, 20.);
            p.close();
            p.finish().unwrap()
        };
        self.gradient(
            &opening(0.),
            false,
            &[
                (0., 0x262834),
                (0.22, 0x16171e),
                (0.75, 0x6b707f),
                (1., 0x9298a6),
            ],
        );
        self.gradient(
            &opening(0.12),
            false,
            &[(0., 0x08090d), (0.78, 0x101015), (1., 0x292c35)],
        );
    }

    fn grain(&mut self) {
        // A reproducible fine, achromatic dither across the anodizing.
        let mut seed = 23u32;
        let stride = self.image.width() as usize * 4;
        let s = self.scale as usize;
        for row in self
            .image
            .data_mut()
            .chunks_exact_mut(stride)
            .skip(TOP as usize * s)
            .take(276 * s)
        {
            for p in row
                .chunks_exact_mut(4)
                .skip(LEFT as usize * s)
                .take(1008 * s)
            {
                if p[0] > 175 {
                    continue;
                }
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = (seed % 7) as i8 - 3;
                for v in &mut p[..3] {
                    *v = v.saturating_add_signed(noise);
                }
            }
        }
    }

    pub(super) fn engrave(&mut self, font: &Font) {
        // Recessed strokes catch light only along the lower edge.
        for (d, ink) in [(0.085, 0x777b88), (0., 0x363946)] {
            let d = if self.orientation == Orientation::WheelLeft {
                -d
            } else {
                d
            };
            self.label(
                font,
                "ECHO NANO",
                (LEFT + 5.5 * MM + d * MM, TOP + 85. + d * MM),
                16.,
                ink,
                true,
            );
            let (x, y) = (15. + d, 11.5 + d);
            self.line((x - 3., y), (x + 3., y), 0.46, ink);
            self.line((x, y - 3.), (x, y + 3.), 0.46, ink);
            for sign in [-1., 1.] {
                self.line((x, y), (x + 1.85 * sign, y - 1.04 * sign), 0.45, ink);
                self.line(
                    (x + 1.5 * sign, y + 0.83 * sign),
                    (x + 1.5 * sign, y + 1.55 * sign),
                    0.46,
                    ink,
                );
            }
        }
    }
}
