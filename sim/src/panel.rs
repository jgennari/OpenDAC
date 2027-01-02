//! Orthographic front elevation. Hardware geometry is in mm relative to the
//! top left of the extrusion. Desktop controls and hits use logical pixels.
use fontdue::Font;
use opendac::ui::Framebuffer;
use tiny_skia::*;

mod chassis;
mod controls;
mod desktop;
mod display;
mod target;
pub use target::{Target, TargetHit, target_hit};

pub const WIDTH: u32 = 1120;
pub const HEIGHT: u32 = 516;
const BAR_HEIGHT: f32 = 78.;
const HEADER_Y: f32 = BAR_HEIGHT / 2.;
const FOOTER_Y: f32 = HEIGHT as f32 - HEADER_Y;
const BUTTON_Y: f32 = HEADER_Y - 17.;
const MM: f32 = 12.;
const LEFT: f32 = 56.;
const TOP: f32 = (HEIGHT as f32 - CASE_HEIGHT * MM) / 2.;
const CASE_HEIGHT: f32 = 23.;
const BOTTOM: f32 = TOP + CASE_HEIGHT * MM;
pub const CENTER: (f32, f32) = (LEFT + 79.25 * MM, (TOP + BOTTOM) / 2.);
const BOOT_LOADER: [f32; 4] = [932., BUTTON_Y, 132., 34.];
const CONFIRM_LOADER: [f32; 4] = [776., BUTTON_Y, 144., 34.];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Previous,
    Play,
    Next,
    Wheel,
    BootLoader,
    CancelLoader,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Loader {
    #[default]
    Ready,
    Confirming,
    Requested,
    QueueFailed,
}

impl Loader {
    pub fn hit(self, (x, y): (f32, f32)) -> Option<Control> {
        let inside = |[left, top, width, height]: [f32; 4]| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        };
        match self {
            Self::Ready | Self::QueueFailed if inside(BOOT_LOADER) => Some(Control::BootLoader),
            Self::Confirming if inside(CONFIRM_LOADER) => Some(Control::BootLoader),
            Self::Confirming if inside(BOOT_LOADER) => Some(Control::CancelLoader),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    WheelLeft,
    #[default]
    WheelRight,
}

impl Orientation {
    pub fn guest_input(self, event: opendac::ui::Event) -> opendac::ui::Event {
        match self {
            Self::WheelRight => event,
            Self::WheelLeft => opendac_sim::nano::reverse_controls(event),
        }
    }

    pub fn guest_frame(self, frame: &Framebuffer) -> Framebuffer {
        let mut view = frame.clone();
        if self == Self::WheelLeft {
            view.rotate_180();
        }
        view
    }

    pub fn toggle(&mut self) {
        *self = match self {
            Self::WheelLeft => Self::WheelRight,
            Self::WheelRight => Self::WheelLeft,
        };
    }

    // A half turn about the chassis center is its own inverse. Desktop
    // coordinates are outside this transform.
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
        let font = Font::from_bytes(
            include_bytes!("../web/fonts/LiberationSans-Bold.ttf") as &[u8],
            Default::default(),
        )
        .expect("bundled Liberation Sans Bold");
        canvas.desktop();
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
    pub fn draw_empty(&self, error: Option<&str>) -> Pixmap {
        let mut c = Canvas {
            image: Pixmap::new(self.0.image.width(), self.0.image.height()).unwrap(),
            ..self.0
        };
        c.image.fill(color(0xf6f7f9));
        c.desktop_shape(
            &rounded([0., BAR_HEIGHT - 1., WIDTH as f32, 1.], 0.),
            0xd8dde4,
        );
        c.centered_label(&self.1, "No firmware loaded", 229., 26., 0x263646);
        let prompt = if cfg!(target_arch = "wasm32") {
            "Import a binary under Firmware below the emulator, then choose Run."
        } else {
            "Open or drop Nano firmware, including .IMG files, to start the emulator."
        };
        c.centered_label(&self.1, prompt, 263., 16., 0x535e69);
        if let Some(error) = error {
            c.centered_label(&self.1, error, 299., 14., 0x9b3c3c);
        }
        if !cfg!(target_arch = "wasm32") {
            c.centered_label(
                &self.1,
                "Third-party RKnanoFW support is experimental and emulator-only.",
                327.,
                14.,
                0x535e69,
            );
        }
        c.image
    }
    pub fn draw_nano(
        &self,
        frame: &Framebuffer,
        steps: i32,
        pressed: Option<Control>,
        connected: bool,
        loader: Loader,
    ) -> Pixmap {
        let mut c = self.draw_controls(frame, steps, pressed);
        // On the web, the HTML toolbar covers this footer without changing panel geometry.
        c.shortcuts(&self.1);
        c.label(
            &self.1,
            "Drag or scroll the wheel",
            (56., FOOTER_Y + 5.),
            13.,
            0x535e69,
            false,
        );
        if connected && !cfg!(target_arch = "wasm32") {
            c.loader(&self.1, loader, pressed);
        }
        c.image
    }
    fn draw_controls(&self, frame: &Framebuffer, steps: i32, pressed: Option<Control>) -> Canvas {
        let mut c = Canvas {
            image: self.0.image.clone(),
            ..self.0
        };
        c.oled(frame);
        c.wheel(steps, pressed == Some(Control::Wheel));
        c.buttons(pressed);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_buttons_draw_in_their_desktop_hit_targets() {
        for orientation in [Orientation::WheelLeft, Orientation::WheelRight] {
            let panel = Panel::new(1, orientation);
            let draw = |connected, loader| {
                panel.draw_nano(&Framebuffer::default(), 0, None, connected, loader)
            };
            let offline = draw(false, Loader::Ready);
            let ready = draw(true, Loader::Ready);
            let confirming = draw(true, Loader::Confirming);
            let requested = draw(true, Loader::Requested);
            let failed = draw(true, Loader::QueueFailed);
            let boot = (998, 32);
            let confirm = (848, 32);
            let click = |loader: Loader, (x, y)| loader.hit((x as f32, y as f32));
            assert_eq!(click(Loader::Ready, boot), Some(Control::BootLoader));
            assert_eq!(
                click(Loader::Confirming, confirm),
                Some(Control::BootLoader)
            );
            assert_eq!(click(Loader::Confirming, boot), Some(Control::CancelLoader));
            assert_eq!(click(Loader::Requested, boot), None);
            let pixel = |image: &Pixmap, (x, y)| image.pixel(x, y);
            assert_ne!(pixel(&ready, boot), pixel(&offline, boot));
            assert_eq!(pixel(&requested, boot), pixel(&offline, boot));
            assert_eq!(pixel(&confirming, boot), pixel(&ready, boot));
            assert_ne!(pixel(&confirming, confirm), pixel(&ready, confirm));
            assert_ne!(failed.data(), ready.data());
        }
    }

    #[test]
    fn expanded_targets_leave_the_glass_and_button_gap_inactive() {
        for orientation in [Orientation::WheelLeft, Orientation::WheelRight] {
            let hit = |x, y| {
                let (x, y) = orientation.point((x, y));
                orientation.hit(x, y)
            };
            assert_eq!(hit(608., BOTTOM + 28.), Some(orientation.rocker()[0]));
            assert_eq!(hit(704., BOTTOM - 11.), Some(orientation.rocker()[1]));
            assert_eq!(hit(770., BOTTOM + 9.), None);
            assert_eq!(hit(827., BOTTOM - 6.), Some(Control::Play));
            for x in [608., 704., 827.] {
                assert_eq!(hit(x, TOP - 9.), None);
                assert_eq!(hit(x, CENTER.1), None);
            }
            assert_eq!(hit(CENTER.0, CENTER.1 - 95.), Some(Control::Wheel));
            assert_eq!(hit(998., BOTTOM + 20.), None);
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
            for y in CENTER.1 as usize - 96..CENTER.1 as usize + 96 {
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
                assert_eq!(rest.image.pixels()[index(BOTTOM + 15.)].alpha(), 255);
                assert_eq!(down.image.pixels()[index(BOTTOM + 15.)].alpha(), 0);
                assert_eq!(down.image.pixels()[index(BOTTOM + 4.)].alpha(), 255);
            }
        }
    }
}
