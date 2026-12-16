//! Orthographic front elevation. Hardware geometry is in mm relative to the
//! top left of the extrusion. Desktop controls and hits use logical pixels.
use super::playback::State;
use echolab::ui::Framebuffer;
use fontdue::Font;
use tiny_skia::*;

mod chassis;
mod controls;
mod desktop;
mod display;

pub const WIDTH: u32 = 1120;
pub const HEIGHT: u32 = 460;
const MM: f32 = 12.;
const LEFT: f32 = 56.;
const TOP: f32 = 64.;
pub const CENTER: (f32, f32) = (LEFT + 79.25 * MM, TOP + 11.5 * MM);
const SAVE: [f32; 4] = [932., 394., 132., 36.];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Previous,
    Play,
    Export,
    Next,
    Wheel,
}

pub fn hit(x: f32, y: f32) -> Option<Control> {
    let [sx, sy, w, h] = SAVE;
    if (sx..sx + w).contains(&x) && (sy..sy + h).contains(&y) {
        return Some(Control::Export);
    }
    if (x - CENTER.0).abs() < 48. && (y - CENTER.1).abs() < 102. {
        return Some(Control::Wheel);
    }
    if (TOP - 32. ..TOP + 14.).contains(&y) {
        return match (x - LEFT) / MM {
            41.0..50.0 => Some(Control::Previous),
            50.0..59.0 => Some(Control::Next),
            60.0..68.5 => Some(Control::Play),
            _ => None,
        };
    }
    None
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
fn polygon(points: &[(f32, f32)]) -> Path {
    let mut p = PathBuilder::new();
    p.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        p.line_to(x, y);
    }
    p.close();
    p.finish().unwrap()
}

struct Canvas {
    image: Pixmap,
    scale: u32,
}
impl Canvas {
    fn transform(&self) -> Transform {
        let s = self.scale as f32;
        Transform::from_row(MM * s, 0., 0., MM * s, LEFT * s, TOP * s)
    }
    fn fill(&mut self, path: &Path, shader: Shader, transform: Transform) {
        self.image.fill_path(
            path,
            &Paint {
                shader,
                ..Default::default()
            },
            FillRule::EvenOdd,
            transform,
            None,
        );
    }
    fn solid(&mut self, path: &Path, rgb: u32) {
        self.fill(path, Shader::SolidColor(color(rgb)), self.transform());
    }
    fn gradient(&mut self, path: &Path, horizontal: bool, stops: &[(f32, u32)]) {
        let b = path.bounds();
        let start = Point::from_xy(b.left(), b.top());
        let end = if horizontal {
            Point::from_xy(b.right(), b.top())
        } else {
            Point::from_xy(b.left(), b.bottom())
        };
        let shader = LinearGradient::new(
            start,
            end,
            stops
                .iter()
                .map(|&(t, rgb)| GradientStop::new(t, color(rgb)))
                .collect(),
            SpreadMode::Pad,
            Transform::identity(),
        )
        .unwrap();
        self.fill(path, shader, self.transform());
    }
    fn rect(&mut self, bounds: [f32; 4], r: f32, top: u32, bottom: u32) {
        self.gradient(&rounded(bounds, r), false, &[(0., top), (1., bottom)]);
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
        canvas.desktop(&font);
        canvas.chassis(&font);
        canvas.glass();
        Self(canvas, font)
    }
    pub fn draw(
        &self,
        frame: &Framebuffer,
        state: State,
        steps: i32,
        pressed: Option<Control>,
        music: bool,
    ) -> Pixmap {
        let mut c = Canvas {
            image: self.0.image.clone(),
            scale: self.0.scale,
        };
        c.oled(frame);
        c.wheel(steps, pressed == Some(Control::Wheel));
        c.buttons(pressed);
        c.status(&self.1, state, pressed == Some(Control::Export), music);
        c.image
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_targets_leave_the_glass_and_button_gap_inactive() {
        assert_eq!(hit(608., 36.), Some(Control::Previous));
        assert_eq!(hit(704., 75.), Some(Control::Next));
        assert_eq!(hit(770., 55.), None);
        assert_eq!(hit(827., 70.), Some(Control::Play));
        assert_eq!(hit(CENTER.0, CENTER.1 - 95.), Some(Control::Wheel));
        assert_eq!(hit(662., 202.), None);
        assert_eq!(hit(998., 360.), None);
    }

    #[test]
    fn turning_moves_the_knurl_without_moving_the_shoulders() {
        let mut canvas = Canvas {
            image: Pixmap::new(WIDTH, HEIGHT).unwrap(),
            scale: 1,
        };
        canvas.wheel(0, false);
        let rest = canvas.image.clone();
        canvas.wheel(-1, false);
        assert_ne!(rest.data(), canvas.image.data());
        for y in 106..298 {
            let shoulder = y * WIDTH as usize + CENTER.0 as usize + 29;
            assert_eq!(rest.pixels()[shoulder], canvas.image.pixels()[shoulder]);
        }
        canvas.wheel(60, false);
        assert_eq!(rest.data(), canvas.image.data());
    }
}
