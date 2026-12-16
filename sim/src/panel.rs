//! Paint the static case once per display scale. Only the indicator, pressed
//! controls and the 1-bit display change when turning the wheel.
use super::playback::State;
use echolab::ui::Framebuffer;
use fontdue::Font;
use std::f32::consts::TAU;
use tiny_skia::*;

pub const WIDTH: u32 = 820;
pub const HEIGHT: u32 = 462;
pub const CENTER: (f32, f32) = (641., 202.);
const INK: u32 = 0x25292b;
const ORANGE: u32 = 0xf3622b;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Previous,
    Play,
    Export,
    Next,
    Wheel,
}
const KEYS: [Control; 3] = [Control::Previous, Control::Play, Control::Next];

pub fn hit(x: f32, y: f32) -> Option<Control> {
    if (397.0..509.).contains(&x) && (58.0..90.).contains(&y) {
        return Some(Control::Export);
    }
    if (x - CENTER.0).hypot(y - CENTER.1) <= 94. {
        return Some(Control::Wheel);
    }
    KEYS.into_iter().enumerate().find_map(|(i, k)| {
        let left = 84. + i as f32 * 144.;
        ((left..left + 136.).contains(&x) && (273.0..333.).contains(&y)).then_some(k)
    })
}

fn color(rgb: u32) -> Color {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color::from_rgba8(r, g, b, 255)
}
fn rounded([x, y, w, h]: [f32; 4], r: f32) -> Path {
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.quad_to(x + w, y, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.quad_to(x + w, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.quad_to(x, y + h, x, y + h - r);
    p.line_to(x, y + r);
    p.quad_to(x, y, x + r, y);
    p.close();
    p.finish().unwrap()
}

struct Canvas {
    image: Pixmap,
    scale: u32,
}
impl Canvas {
    fn transform(&self) -> Transform {
        Transform::from_scale(self.scale as f32, self.scale as f32)
    }
    fn shape(&mut self, path: Path, top: u32, bottom: u32) {
        let b = path.bounds();
        let shader = if top == bottom {
            Shader::SolidColor(color(top))
        } else {
            LinearGradient::new(
                Point::from_xy(0., b.top()),
                Point::from_xy(0., b.bottom()),
                vec![
                    GradientStop::new(0., color(top)),
                    GradientStop::new(1., color(bottom)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap()
        };
        self.image.fill_path(
            &path,
            &Paint {
                shader,
                ..Default::default()
            },
            FillRule::EvenOdd,
            self.transform(),
            None,
        );
    }
    fn rect(&mut self, b: [f32; 4], r: f32, top: u32, bottom: u32) {
        self.shape(rounded(b, r), top, bottom)
    }
    fn disc(&mut self, x: f32, y: f32, r: f32, top: u32, bottom: u32) {
        self.shape(PathBuilder::from_circle(x, y, r).unwrap(), top, bottom)
    }
    fn line(&mut self, a: (f32, f32), b: (f32, f32), width: f32, rgb: u32) {
        let mut p = PathBuilder::new();
        p.move_to(a.0, a.1);
        p.line_to(b.0, b.1);
        let mut paint = Paint::default();
        paint.set_color(color(rgb));
        self.image.stroke_path(
            &p.finish().unwrap(),
            &paint,
            &Stroke {
                width,
                line_cap: LineCap::Round,
                ..Default::default()
            },
            self.transform(),
            None,
        );
    }
    fn label(
        &mut self,
        font: &Font,
        text: &str,
        at: (f32, f32),
        size: f32,
        tracking: f32,
        rgb: u32,
    ) {
        let s = self.scale as f32;
        let mut x = at.0 * s;
        let baseline = (at.1 * s) as i32;
        let width = self.image.width() as i32;
        let [_, r, g, b] = rgb.to_be_bytes();
        for ch in text.chars() {
            let (m, mask) = font.rasterize(ch, size * s);
            for (i, alpha) in mask.into_iter().enumerate() {
                let px = x.round() as i32 + m.xmin + (i % m.width) as i32;
                let py = baseline - m.ymin - m.height as i32 + (i / m.width) as i32;
                let j = ((py * width + px) * 4) as usize;
                let a = u32::from(alpha);
                for (dst, src) in self.image.data_mut()[j..j + 3].iter_mut().zip([r, g, b]) {
                    *dst = ((u32::from(src) * a + u32::from(*dst) * (255 - a)) / 255) as u8;
                }
            }
            x += m.advance_width + tracking * s;
        }
    }

    fn case(&mut self, font: &Font) {
        self.rect([0., 0., 820., 462.], 0., 0xe6e8e9, 0xc8cdd0);
        // Layered contact shadow under the lip.
        let mut shade = Paint::default();
        shade.set_color_rgba8(24, 27, 34, 4);
        let interior = rounded([44., 56., 732., 319.], 36.);
        for i in 0..22 {
            let d = i as f32;
            let mut ring = PathBuilder::new();
            ring.push_path(&rounded(
                [43. - d, 55. - d * 0.55, 734. + d * 2., 338. + d],
                37. + d,
            ));
            ring.push_path(&interior);
            self.image.fill_path(
                &ring.finish().unwrap(),
                &shade,
                FillRule::EvenOdd,
                self.transform(),
                None,
            );
        }
        // Skip the area covered by the face when painting the bevels.
        for (bounds, r, light, dark) in [
            ([39., 37., 742., 350.], 39., 0xb1b3b2, 0x696e70),
            ([40., 35., 740., 349.], 38., 0xf2f3ef, 0x999b98),
            ([40., 34., 740., 343.], 38., 0xffffff, 0xc7c9c6),
        ] {
            let mut edge = PathBuilder::new();
            edge.push_path(&rounded(bounds, r));
            edge.push_path(&interior);
            self.shape(edge.finish().unwrap(), light, dark);
        }
        self.rect([42., 37., 736., 338.], 36., 0xf6f6f0, 0xdadbd6);
        for (i, h) in [8., 17., 25., 13., 6.].into_iter().enumerate() {
            let x = 87. + i as f32 * 5.;
            self.line((x, 74. - h / 2.), (x, 74. + h / 2.), 3., ORANGE);
        }
        self.label(font, "EchoLab", (117., 82.), 23., -0.85, INK);

        // Recessed smoke glass and dark display well.
        self.rect([82., 103., 428., 144.], 16., 0x949793, 0xffffff);
        self.rect([84., 105., 424., 140.], 14., 0x0a0c0c, 0x4c5152);
        self.rect([86., 107., 420., 136.], 12., 0x2a3033, 0x15191c);
        self.rect([99., 122., 394., 106.], 6., 0x0a1013, 0x11191b);
        for (i, k) in KEYS.into_iter().enumerate() {
            self.key(i, k, false);
        }
        self.label(font, "PRESET", (129., 354.), 10., 1.6, 0x555958);
        self.label(font, "PLAY / STOP", (255., 354.), 10., 1.6, 0x555958);
        self.label(font, "PRESET", (417., 354.), 10., 1.6, 0x555958);
        self.wheel();
        self.label(font, "PUSH SELECT", (546., 354.), 10., 1.2, 0x555958);
        self.disc(641., 350., 1.7, ORANGE, ORANGE);
        self.label(font, "HOLD BACK", (663., 354.), 10., 1.2, 0x555958);
        let mut x = 46.;
        for (key, w, action, advance) in [
            ("UP / DN", 60., "Turn", 119.),
            ("ENTER", 56., "Select", 123.),
            ("ESC", 40., "Back", 100.),
            ("[  /  ]", 46., "Presets", 124.),
            ("SPACE", 58., "Play / Stop", 157.),
            ("W", 28., "Save WAV", 0.),
        ] {
            self.rect([x, 413., w, 23.], 5., 0xf6f7f8, 0xe2e5e7);
            self.label(font, key, (x + 9., 429.), 11., 0.2, 0x393f44);
            self.label(font, action, (x + w + 8., 429.), 13., 0., 0x42494e);
            x += advance;
        }
    }
    fn key(&mut self, i: usize, k: Control, pressed: bool) {
        let x = 84. + i as f32 * 144.;
        let y = if pressed { 279. } else { 273. };
        let (top, bottom, side, icon) = if k == Control::Play {
            (0xff8955, 0xf35b20, 0x9a3611, 0x34241a)
        } else {
            (0x494f52, 0x282c2f, 0x141719, 0xf3f4ed)
        };
        self.rect([x - 1., 272., 138., 63.], 12., 0x777973, 0xfafbf7);
        self.rect([x, 273., 136., 60.], 11., 0x141819, side);
        self.rect(
            [x + 1., y, 134., 53.],
            10.,
            if k == Control::Play {
                0xffc095
            } else {
                0x8c9294
            },
            bottom,
        );
        self.rect([x + 2., y + 2., 132., 50.], 9., top, bottom);
        let cy = y + 27.;
        let cx = x + 68.;
        let sign = if i == 0 { -1. } else { 1. };
        let mut p = PathBuilder::new();
        if k == Control::Play {
            p.move_to(cx - 6., cy - 10.);
            p.line_to(cx + 10., cy);
            p.line_to(cx - 6., cy + 10.);
        } else {
            p.move_to(cx - sign * 8., cy - 8.);
            p.line_to(cx + sign * 5., cy);
            p.line_to(cx - sign * 8., cy + 8.);
            self.line(
                (cx + sign * 7., cy - 7.),
                (cx + sign * 7., cy + 7.),
                3.,
                icon,
            );
        }
        p.close();
        self.shape(p.finish().unwrap(), icon, icon);
    }
    fn wheel(&mut self) {
        let (x, y) = CENTER;
        for i in 0..60 {
            let a = i as f32 * TAU / 60.;
            let major = i % 5 == 0;
            self.line(
                polar(a, 106.),
                polar(a, if major { 115. } else { 110. }),
                if major { 2. } else { 1. },
                if major { 0x636868 } else { 0x989c9a },
            );
        }
        self.disc(x, y + 2., 100., 0x888d88, 0xffffff);
        self.disc(x, y + 2., 98., 0x363a3b, 0xa2a49f);
        self.disc(x, y + 5., 95., 0x212425, 0x101415);
        self.disc(x, y, 94., 0x676d6d, 0x202427);
        for i in 0..120 {
            let a = i as f32 * TAU / 120.;
            self.line(polar(a, 85.), polar(a, 93.), 2., 0x161a1c);
        }
        self.disc(x, y, 87., 0x909597, 0x131616);
        self.disc(x, y, 85., 0x454b4e, 0x202427);
        self.disc(x, y, 64., 0x15191a, 0x555a5b);
        self.disc(x, y, 62., 0x111417, 0x141618);
        self.disc(x, y - 1., 60., 0x5c6265, 0x1a1c1d);
        self.disc(x, y - 1., 58., 0x383e41, 0x282c30);
        self.disc(x, y - 1., 9., 0x161b1c, 0x565a5b);
        self.disc(x, y - 1., 7., 0x282d2e, 0x3b4142);
    }
}

fn polar(a: f32, r: f32) -> (f32, f32) {
    (CENTER.0 + a.sin() * r, CENTER.1 - a.cos() * r)
}

pub struct Panel(Canvas, Font);
impl Panel {
    pub fn new(scale: u32) -> Self {
        let mut canvas = Canvas {
            image: Pixmap::new(WIDTH * scale, HEIGHT * scale).unwrap(),
            scale,
        };
        let font = [
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
        .into_iter()
        .find_map(|path| Font::from_bytes(std::fs::read(path).ok()?, Default::default()).ok())
        .expect("Install Arial, Liberation Sans or DejaVu Sans");
        canvas.case(&font);
        Self(canvas, font)
    }
    pub fn draw(
        &self,
        frame: &Framebuffer,
        state: State,
        steps: i32,
        pressed: Option<Control>,
    ) -> Pixmap {
        let mut c = Canvas {
            image: self.0.image.clone(),
            scale: self.0.scale,
        };
        if let Some(i) = KEYS.iter().position(|k| Some(*k) == pressed) {
            c.key(i, KEYS[i], true);
        }
        if state == State::Playing {
            c.rect([230., 275., 132., 50.], 9., 0xff8955, 0xf35b20);
            c.rect([287., 291., 18., 18.], 2., 0x34241a, 0x34241a);
        }
        let (status, led) = match state {
            State::Stopped => ("STOPPED", 0x878d8b),
            State::Playing => ("PLAYING", 0x008254),
            State::Failed => ("AUDIO ERROR", 0xba3819),
        };
        c.disc(249., 74., 4., led, led);
        c.label(&self.1, status, (262., 78.), 12., 1., INK);
        let y = if pressed == Some(Control::Export) {
            61.
        } else {
            58.
        };
        c.rect([397., 58., 112., 33.], 8., 0x949a99, 0x777e7c);
        c.rect([398., y, 110., 29.], 7., 0xffffff, 0xd9dedc);
        c.label(&self.1, "SAVE WAV", (416., y + 19.), 12., 1.2, INK);
        if pressed == Some(Control::Wheel) {
            c.disc(CENTER.0, CENTER.1, 10., ORANGE, ORANGE);
        }
        let angle = steps.rem_euclid(60) as f32 * TAU / 60.;
        c.line(polar(angle, 69.), polar(angle, 81.), 4., ORANGE);
        let pitch = 3 * c.scale as usize;
        let dot = pitch - usize::from(pitch >= 6);
        let width = c.image.width() as usize;
        let data = c.image.data_mut();
        for y in 0..32 {
            for x in 0..128 {
                let pixel = if frame.pixel(x, y) {
                    [186, 249, 255, 255]
                } else {
                    [16, 27, 30, 255]
                };
                let start = (width * (127 * c.scale as usize + y * pitch)
                    + 104 * c.scale as usize
                    + x * pitch)
                    * 4;
                for line in 0..dot {
                    let offset = start + line * width * 4;
                    for dest in data[offset..offset + dot * 4].chunks_exact_mut(4) {
                        dest.copy_from_slice(&pixel);
                    }
                }
            }
        }
        c.image
    }
}
