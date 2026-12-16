use super::*;

impl Canvas {
    fn desktop_shape(&mut self, path: &Path, rgb: u32) {
        let s = self.scale as f32;
        self.fill(
            path,
            Shader::SolidColor(color(rgb)),
            Transform::from_scale(s, s),
        );
    }
    // Only desktop text and the rotated model engraving use host fonts.
    pub(super) fn label(
        &mut self,
        font: &Font,
        text: &str,
        at: (f32, f32),
        size: f32,
        rgb: u32,
        vertical: bool,
    ) {
        let s = self.scale as f32;
        let mut advance = 0.;
        let width = self.image.width() as i32;
        let [_, r, g, b] = rgb.to_be_bytes();
        let pixels = self.image.data_mut();
        for ch in text.chars() {
            let (m, mask) = font.rasterize(ch, size * s);
            for (i, alpha) in mask.into_iter().enumerate() {
                let u = advance as i32 + m.xmin + (i % m.width) as i32;
                let v = -m.ymin - m.height as i32 + (i / m.width) as i32;
                let (dx, dy) = if vertical { (-v, u) } else { (u, v) };
                let x = (at.0 * s).round() as i32 + dx;
                let y = (at.1 * s).round() as i32 + dy;
                let (x, y) = if vertical && self.orientation == Orientation::WheelLeft {
                    (width - 1 - x, (2. * CENTER.1 * s) as i32 - 1 - y)
                } else {
                    (x, y)
                };
                let j = ((y * width + x) * 4) as usize;
                let a = u32::from(alpha);
                for (dst, src) in pixels[j..j + 3].iter_mut().zip([r, g, b]) {
                    *dst = ((u32::from(src) * a + u32::from(*dst) * (255 - a)) / 255) as u8;
                }
            }
            advance += m.advance_width + if vertical { 0.9 * s } else { 0. };
        }
    }
    pub(super) fn desktop(&mut self, font: &Font) {
        // Separate diffuse and contact shadows. The latter falls away very
        // rapidly from the bottom edge, even near the clipped corners.
        let s = self.scale as f32;
        let stride = self.image.width() as usize * 4;
        for (row, scan) in self.image.data_mut().chunks_exact_mut(stride).enumerate() {
            let y = row as f32 / s;
            let ambient = 240. - y * 0.038;
            let dy = ((y - 236.).abs() - 102.).max(0.);
            let soft = 34. * (-dy * dy / 970.).exp();
            let contact = 66. * (-((y - 338.) / 8.).powi(2)).exp();
            for (col, p) in scan.chunks_exact_mut(4).enumerate() {
                let x = col as f32 / s;
                let dx = ((x - 562.).abs() - 477.).max(0.);
                let foot = ((self.orientation.point((x, y)).0 - 550.).abs() - 460.).max(0.);
                let v = ambient
                    - soft * (-dx * dx / 780.).exp()
                    - contact * (-foot * foot / 440.).exp();
                p.copy_from_slice(&[v as u8, (v + 1.) as u8, (v + 3.) as u8, 255]);
            }
        }
        for (x, key, w, action) in [
            (190., "Up / Down", 84., "Turn"),
            (332., "Enter", 53., "Select"),
            (454., "Esc", 40., "Back"),
            (550., "[  /  ]", 47., "Prev/Next"),
            (690., "R", 30., "Rotate"),
            (782., "Space", 60., ""),
        ] {
            self.desktop_shape(&rounded([x, 400., w, 25.], 6.), 0xc6c8cd);
            self.desktop_shape(&rounded([x, 400., w, 23.5], 6.), 0xf4f5f6);
            self.label(font, key, (x + 10., 416.), 13., 0x444853, false);
            self.label(font, action, (x + w + 9., 416.), 13., 0x535661, false);
        }
    }
    pub(super) fn status(&mut self, font: &Font, state: State, pressed: bool, music: bool) {
        let (text, led) = match state {
            State::Stopped => ("STOPPED", 0x797e8a),
            State::Playing => ("PLAYING", 0x317367),
            State::Paused => ("PAUSED", 0xb1702a),
            State::Failed => ("AUDIO ERROR", 0xa34b4b),
        };
        self.desktop_shape(&PathBuilder::from_circle(61., 411.5, 4.5).unwrap(), led);
        self.label(font, text, (75., 416.), 13., 0x3a3e49, false);
        self.label(
            font,
            if music { "Play / Pause" } else { "Play / Stop" },
            (851., 416.),
            13.,
            0x535661,
            false,
        );
        if music {
            self.label(
                font,
                "Drop a folder here",
                (945., 416.),
                13.,
                0x535661,
                false,
            );
            return;
        }
        let [x, y, w, h] = SAVE;
        self.desktop_shape(
            &rounded(SAVE, 9.),
            if pressed { 0x232630 } else { 0x3e414c },
        );
        let baseline = y + h * 0.5 + 4. + if pressed { 1. } else { 0. };
        self.label(font, "Save WAV", (x + 15., baseline), 14., 0xffffff, false);
        self.desktop_shape(
            &rounded([x + w - 37., baseline - 15., 24., 22.], 5.),
            0x626673,
        );
        self.label(font, "W", (x + w - 31., baseline), 13., 0xffffff, false);
    }
}
