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
const CASE_HEIGHT: f32 = 23.;
const BOTTOM: f32 = TOP + CASE_HEIGHT * MM;
pub const CENTER: (f32, f32) = (LEFT + 79.25 * MM, (TOP + BOTTOM) / 2.);
const SAVE: [f32; 4] = [932., 394., 132., 36.];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Previous,
    Play,
    Export,
    Next,
    Wheel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    #[default]
    WheelLeft,
    WheelRight,
}

impl Orientation {
    pub fn toggle(&mut self) {
        *self = match self {
            Self::WheelLeft => Self::WheelRight,
            Self::WheelRight => Self::WheelLeft,
        };
    }

    // A half turn about the chassis center is its own inverse. Desktop
    // coordinates are outside this transform, including the export button.
    fn point(self, (x, y): (f32, f32)) -> (f32, f32) {
        match self {
            Self::WheelLeft => (WIDTH as f32 - x, 2. * CENTER.1 - y),
            Self::WheelRight => (x, y),
        }
    }

    // Chassis-local order. Keep Previous on the viewer's left after rotation.
    fn rocker(self) -> [Control; 2] {
        match self {
            Self::WheelLeft => [Control::Next, Control::Previous],
            Self::WheelRight => [Control::Previous, Control::Next],
        }
    }

    pub fn hit(self, x: f32, y: f32) -> Option<Control> {
        let [sx, sy, w, h] = SAVE;
        if (sx..sx + w).contains(&x) && (sy..sy + h).contains(&y) {
            return Some(Control::Export);
        }
        let (x, y) = self.point((x, y));
        if (x - CENTER.0).abs() < 48. && (y - CENTER.1).abs() < 102. {
            return Some(Control::Wheel);
        }
        if (BOTTOM - 14. ..BOTTOM + 32.).contains(&y) {
            return match (x - LEFT) / MM {
                41.0..50.0 => Some(self.rocker()[0]),
                50.0..59.0 => Some(self.rocker()[1]),
                60.0..68.5 => Some(Control::Play),
                _ => None,
            };
        }
        None
    }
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
    orientation: Orientation,
    transform: Transform,
}
impl Canvas {
    fn new(scale: u32, orientation: Orientation) -> Self {
        let s = scale as f32;
        let (x, y) = orientation.point((LEFT, TOP));
        let pitch = if orientation == Orientation::WheelLeft {
            -MM * s
        } else {
            MM * s
        };
        Self {
            image: Pixmap::new(WIDTH * scale, HEIGHT * scale).unwrap(),
            scale,
            orientation,
            transform: Transform::from_row(pitch, 0., 0., pitch, x * s, y * s),
        }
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
        self.fill(path, Shader::SolidColor(color(rgb)), self.transform);
    }
    fn gradient(&mut self, path: &Path, horizontal: bool, stops: &[(f32, u32)]) {
        let b = path.bounds();
        let start = Point::from_xy(b.left(), b.top());
        let end = if horizontal {
            Point::from_xy(b.right(), b.top())
        } else {
            Point::from_xy(b.left(), b.bottom())
        };
        // Vertical lighting stays overhead when the hardware turns.
        let (start, end) = if !horizontal && self.transform.sy < 0. {
            (end, start)
        } else {
            (start, end)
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
        self.fill(path, shader, self.transform);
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
            self.transform,
            None,
        );
    }
}

pub struct Panel(Canvas, Font);
impl Panel {
    pub fn new(scale: u32, orientation: Orientation) -> Self {
        let mut canvas = Canvas::new(scale, orientation);
        let font = [
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
        .into_iter()
        .find_map(|path| Font::from_bytes(std::fs::read(path).ok()?, Default::default()).ok())
        .expect("Install Arial, Liberation Sans or DejaVu Sans");
        canvas.desktop(&font);
        // The extrusion and glass are vertically symmetric. Light their
        // upper facets from above in either pose, then rotate the markings
        // and moving parts with the hardware.
        let hardware = canvas.transform;
        canvas.transform.sy = MM * scale as f32;
        canvas.transform.ty = TOP * scale as f32;
        canvas.chassis();
        canvas.glass();
        canvas.transform = hardware;
        canvas.engrave(&font);
        Self(canvas, font)
    }
    pub fn orientation(&self) -> Orientation {
        self.0.orientation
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
            ..self.0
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
        for orientation in [Orientation::WheelLeft, Orientation::WheelRight] {
            let hit = |x, y| {
                let (x, y) = orientation.point((x, y));
                orientation.hit(x, y)
            };
            assert_eq!(hit(608., 368.), Some(orientation.rocker()[0]));
            assert_eq!(hit(704., 329.), Some(orientation.rocker()[1]));
            assert_eq!(hit(770., 349.), None);
            assert_eq!(hit(827., 334.), Some(Control::Play));
            for x in [608., 704., 827.] {
                assert_eq!(hit(x, 55.), None);
                assert_eq!(hit(x, CENTER.1), None);
            }
            assert_eq!(hit(CENTER.0, CENTER.1 - 95.), Some(Control::Wheel));
            assert_eq!(hit(998., 360.), None);
        }
    }

    #[test]
    fn turning_moves_the_knurl_without_moving_the_shoulders() {
        for orientation in [Orientation::WheelLeft, Orientation::WheelRight] {
            let mut canvas = Canvas::new(1, orientation);
            canvas.wheel(0, false);
            let rest = canvas.image.clone();
            canvas.wheel(-1, false);
            assert_ne!(rest.data(), canvas.image.data());
            for y in 106..298 {
                let shoulder = y * WIDTH as usize + orientation.point(CENTER).0 as usize + 29;
                assert_eq!(rest.pixels()[shoulder], canvas.image.pixels()[shoulder]);
            }
            canvas.wheel(60, false);
            assert_eq!(rest.data(), canvas.image.data());
        }
    }

    #[test]
    fn each_button_retracts_toward_the_body() {
        for orientation in [Orientation::WheelLeft, Orientation::WheelRight] {
            let mut rest = Canvas::new(1, orientation);
            rest.buttons(None);
            for (key, x) in [
                (orientation.rocker()[0], 608.),
                (orientation.rocker()[1], 704.),
                (Control::Play, 827.),
            ] {
                let mut down = Canvas::new(1, orientation);
                down.buttons(Some(key));
                let index = |y| {
                    let (x, y) = orientation.point((x, y));
                    y as usize * WIDTH as usize + x as usize
                };
                assert_eq!(rest.image.pixels()[index(355.)].alpha(), 255);
                assert_eq!(down.image.pixels()[index(355.)].alpha(), 0);
                assert_eq!(down.image.pixels()[index(344.)].alpha(), 255);
            }
        }
    }
}
