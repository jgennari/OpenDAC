use super::*;

impl Canvas {
    pub(super) fn desktop_shape(&mut self, path: &Path, rgb: u32) {
        let s = self.scale as f32;
        self.fill(
            path,
            Shader::SolidColor(color(rgb)),
            Transform::from_scale(s, s),
        );
    }
    // Only desktop text and the rotated model engraving use the bundled font.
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
    pub(super) fn desktop(&mut self) {
        // Separate diffuse and contact shadows. The latter falls away very
        // rapidly from the bottom edge, even near the clipped corners.
        let s = self.scale as f32;
        let stride = self.image.width() as usize * 4;
        for (row, scan) in self.image.data_mut().chunks_exact_mut(stride).enumerate() {
            let y = row as f32 / s;
            let ambient = 240. - y * 0.038;
            let dy = ((y - (BOTTOM - 104.)).abs() - 102.).max(0.);
            let soft = 34. * (-dy * dy / 970.).exp();
            let contact = 66. * (-((y - (BOTTOM - 2.)) / 8.).powi(2)).exp();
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
        for (y, height) in [(0., BAR_HEIGHT), (HEIGHT as f32 - BAR_HEIGHT, BAR_HEIGHT)] {
            self.desktop_shape(&rounded([0., y, WIDTH as f32, height], 0.), 0xf6f7f9);
        }
        for y in [BAR_HEIGHT - 1., HEIGHT as f32 - BAR_HEIGHT] {
            self.desktop_shape(&rounded([0., y, WIDTH as f32, 1.], 0.), 0xd8dde4);
        }
    }

    pub(super) fn shortcuts(&mut self, font: &Font, play: &str) {
        for (x, key, w, action) in [
            (298., "↑ / ↓", 52., "Turn"),
            (406., "Enter", 51., "Select"),
            (521., "Esc", 39., "Back"),
            (616., "[ / ]", 46., "Previous / Next"),
            (780., "Space", 56., play),
            (946., "R", 27., "Rotate device"),
        ] {
            self.desktop_shape(&rounded([x, FOOTER_Y - 14., w, 28.], 5.), 0xcbd2db);
            self.desktop_shape(
                &rounded([x + 1., FOOTER_Y - 13., w - 2., 25.], 4.),
                0xffffff,
            );
            let text_width: f32 = key
                .chars()
                .map(|ch| font.metrics(ch, 13.).advance_width)
                .sum();
            self.label(
                font,
                key,
                (x + (w - text_width) / 2., FOOTER_Y + 5.),
                13.,
                0x233243,
                false,
            );
            self.label(
                font,
                action,
                (x + w + 8., FOOTER_Y + 5.),
                13.,
                0x475564,
                false,
            );
        }
    }

    pub(super) fn status(&mut self, font: &Font, state: State, music: bool) {
        let (text, led) = match state {
            State::Stopped => ("Stopped", 0x788492),
            State::Playing => ("Playing", 0x18745e),
            State::Paused => ("Paused", 0x9b581e),
            State::Failed => ("Audio error", 0x9b3c3c),
        };
        let y = if music { FOOTER_Y - 9. } else { FOOTER_Y };
        self.desktop_shape(&PathBuilder::from_circle(61., y, 4.).unwrap(), led);
        self.label(font, text, (75., y + 5.), 14., 0x263646, false);
        if music {
            self.label(
                font,
                "Drop a music folder",
                (75., FOOTER_Y + 14.),
                12.,
                0x535e69,
                false,
            );
        }
    }

    pub(super) fn loader(&mut self, font: &Font, loader: Loader, pressed: Option<Control>) {
        let mut button = |bounds: [f32; 4], text, control, fill, ink| {
            let [x, y, _, _] = bounds;
            let down = pressed == Some(control);
            self.desktop_shape(&rounded([x, y + 1., bounds[2], bounds[3]], 8.), 0xcbd2db);
            self.desktop_shape(&rounded(bounds, 8.), if down { 0xc4cdd7 } else { fill });
            self.label(font, text, (x + 15., y + 22.), 14., ink, false);
        };
        match loader {
            Loader::Confirming => {
                button(
                    CONFIRM_LOADER,
                    "Confirm Loader",
                    Control::BootLoader,
                    0x8a402a,
                    0xffffff,
                );
                button(
                    BOOT_LOADER,
                    "Cancel",
                    Control::CancelLoader,
                    0xe6ebf0,
                    0x263646,
                );
                self.label(
                    font,
                    "Reboot the connected device into USB Loader?",
                    (446., HEADER_Y + 5.),
                    13.,
                    0x3a4653,
                    false,
                );
            }
            Loader::Requested => {
                self.label(
                    font,
                    "Loader requested",
                    (948., HEADER_Y + 5.),
                    14.,
                    0x3a4653,
                    false,
                );
            }
            Loader::Ready | Loader::QueueFailed => {
                button(
                    BOOT_LOADER,
                    "Boot to Loader",
                    Control::BootLoader,
                    0xe6ebf0,
                    0x263646,
                );
                if loader == Loader::QueueFailed {
                    self.label(
                        font,
                        "Could not queue loader request",
                        (710., HEADER_Y + 5.),
                        13.,
                        0x9b3c3c,
                        false,
                    );
                }
            }
        }
    }
}
