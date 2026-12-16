use super::*;
use std::f32::consts::TAU;

impl Canvas {
    pub(super) fn buttons(&mut self, pressed: Option<Control>) {
        let [first, second] = self.orientation.rocker();
        let travel = |key| if pressed == Some(key) { 0.65 } else { 0. };
        for (x, w, l, r) in [
            (42., 16., travel(first), travel(second)),
            (61., 6.5, travel(Control::Play), travel(Control::Play)),
        ] {
            let profile = |inset: f32| {
                let mut p = PathBuilder::new();
                let a = x + inset;
                let b = x + w - inset;
                let y = CASE_HEIGHT + 1.5 - inset;
                p.move_to(a, CASE_HEIGHT);
                p.line_to(a, y - l - 0.45);
                p.quad_to(a, y - l, a + 0.6, y - l);
                p.line_to(b - 0.6, y - r);
                p.quad_to(b, y - r, b, y - r - 0.45);
                p.line_to(b, CASE_HEIGHT);
                p.close();
                p.finish().unwrap()
            };
            self.gradient(
                &profile(0.),
                false,
                &[(0., 0x858791), (0.15, 0x41424a), (1., 0x0c0d10)],
            );
            self.gradient(
                &profile(0.1),
                false,
                &[
                    (0., 0x54555c),
                    (0.23, 0x393a40),
                    (0.74, 0x25262b),
                    (1., 0x0c0d10),
                ],
            );
            self.line(
                (x - 0.13, CASE_HEIGHT),
                (x + w + 0.13, CASE_HEIGHT),
                0.21,
                0x0c0d10,
            );
            if l + r > 0. {
                self.line(
                    (x, CASE_HEIGHT - 0.14),
                    (x + w, CASE_HEIGHT - 0.14),
                    0.12,
                    0x35363a,
                );
            }
        }
        for (x, key, sign) in [
            (46., first, -1.),
            (54., second, 1.),
            (64.25, Control::Play, 1.),
        ] {
            // Keep the symbols readable as their physical positions rotate.
            let sign = if key == Control::Play {
                self.transform.sx.signum()
            } else {
                sign
            };
            let y = CASE_HEIGHT + 0.75 - travel(key) * 0.7;
            for (d, ink) in [(0.07, 0x686971), (0., 0x111217)] {
                let d = d * self.transform.sy.signum();
                let a = x - 0.35 * sign;
                let b = x + 0.24 * sign;
                self.solid(
                    &polygon(&[(a, y - 0.33 + d), (b, y + d), (a, y + 0.33 + d)]),
                    ink,
                );
                self.line(
                    (b + 0.16 * sign, y - 0.27 + d),
                    (b + 0.16 * sign, y + 0.27 + d),
                    0.115,
                    ink,
                );
                if key == Control::Play {
                    self.line(
                        (b + 0.39 * sign, y - 0.27 + d),
                        (b + 0.39 * sign, y + 0.27 + d),
                        0.115,
                        ink,
                    );
                }
            }
        }
    }

    pub(super) fn wheel(&mut self, steps: i32, pressed: bool) {
        let s = self.scale as usize;
        let stride = self.image.width() as usize * 4;
        let radius = 96 * s;
        let center = self
            .orientation
            .point((CENTER.0 - if pressed { 3. } else { 0. }, CENTER.1))
            .0 as usize
            * s;
        let top = CENTER.1 as usize * s - radius;
        let data = self.image.data_mut();
        let turn = steps.rem_euclid(60) as f32 / 60.;
        for row in 0..radius * 2 {
            let y = (row as f32 + 0.5) / radius as f32 - 1.;
            // Project grooves of equal angular pitch onto the cylinder.
            // Sample across the row to suppress moire near grazing incidence.
            let mut ridge = 0.;
            for i in 0..8 {
                let v = y + ((i as f32 + 0.5) / 8. - 0.5) / radius as f32;
                let phase = ((v.asin() / TAU - turn) * 163.).rem_euclid(1.);
                ridge += ((1. - (phase - 0.29).abs() * 5.).max(0.) * 0.36
                    - (1. - (phase - 0.76).abs() * 3.4).max(0.) * 0.26)
                    / 8.;
            }
            let diffuse = (1. - y * y).sqrt();
            let shine = (-((y + 0.37) / 0.22).powi(2)).exp();
            let glint = (-((y + 0.34) / 0.065).powi(2)).exp();
            let reflection = (-((y - 0.65) / 0.13).powi(2)).exp();
            let red = 63. + 125. * diffuse - 18. * y + 42. * shine + 24. * reflection;
            let green = 9. + 29. * diffuse - 9. * y + 40. * shine + 10. * reflection;
            let blue = 16. + 30. * diffuse - 7. * y + 36. * shine + 11. * reflection;
            let start = (top + row) * stride + (center - 33 * s) * 4;
            for (col, p) in data[start..start + 66 * s * 4]
                .chunks_exact_mut(4)
                .enumerate()
            {
                let x = (col as f32 + 0.5) / s as f32 - 33.;
                let edge = x.abs();
                let light = if edge < 23. {
                    1. + ridge + glint * 0.07
                } else if edge < 25. {
                    if y.abs() > 0.99 {
                        continue;
                    }
                    if x < 0. { 1.27 } else { 0.66 }
                } else {
                    // Smaller diameter, smooth turned shoulders and a bright rim.
                    if y.abs() > 0.91 {
                        continue;
                    }
                    if edge < 26. {
                        0.53
                    } else if edge < 31. {
                        0.70 + shine * 0.42 + glint * 0.32
                    } else if edge < 32. {
                        1.19
                    } else {
                        0.56
                    }
                };
                let specular = if edge < 23. {
                    ridge.max(0.) * 73.
                } else {
                    glint * 24.
                };
                let k = light * if pressed { 0.89 } else { 1. };
                p.copy_from_slice(&[
                    (red * k) as u8,
                    (green * k + specular) as u8,
                    (blue * k + specular) as u8,
                    255,
                ]);
            }
        }
    }
}
