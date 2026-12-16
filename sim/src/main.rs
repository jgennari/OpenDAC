#![forbid(unsafe_code)]
mod input;
mod panel;
mod wav;

use echolab::ui::{Event, Framebuffer, Ui};
use input::{Press, Source};
use panel::{Control, HEIGHT, Panel, WIDTH};
use softbuffer::{Context, Surface};
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorIcon, Window, WindowId},
};

#[derive(Default)]
struct Instrument {
    ui: Ui,
    steps: i32,
}
impl Instrument {
    fn input(&mut self, event: Event) {
        if let Event::Rotate(n) = event {
            self.steps = self.steps.wrapping_add(n);
        }
        self.ui.input(event);
        if let Some(signal) = self.ui.take_export() {
            let result = wav::export(signal);
            self.ui.export_result(result.is_ok());
            match result {
                Ok(path) => println!("Saved {}", path.display()),
                Err(e) => eprintln!("Cannot export WAV: {e}"),
            }
        }
    }
    fn frame(&self) -> Framebuffer {
        let mut frame = Framebuffer::default();
        self.ui.render(&mut frame);
        frame
    }
}

struct Desktop {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    panel: Panel,
    scale: u32,
    cursor: (f32, f32),
    pressed: Option<Press>,
    scroll: f32,
    instrument: Instrument,
    last_tick: Instant,
}
impl Desktop {
    fn new(el: &ActiveEventLoop) -> Self {
        let attrs = Window::default_attributes()
            .with_title("EchoLab — Desktop Simulator")
            .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
            .with_resizable(false);
        let window = Rc::new(el.create_window(attrs).unwrap());
        let context = Context::new(window.clone()).unwrap();
        let surface = Surface::new(&context, window.clone()).unwrap();
        let scale = window.scale_factor().round() as u32;
        let panel = Panel::new(scale);
        Self {
            window,
            surface,
            scale,
            panel,
            cursor: (0., 0.),
            pressed: None,
            scroll: 0.,
            instrument: Instrument::default(),
            last_tick: Instant::now(),
        }
    }
    fn draw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = (size.width / WIDTH).max(1);
        if scale != self.scale {
            self.panel = Panel::new(scale);
            self.scale = scale;
        }
        let image = self.panel.draw(
            &self.instrument.frame(),
            self.instrument.steps,
            self.pressed.as_ref().map(|p| p.control),
        );
        self.surface
            .resize(
                size.width.try_into().unwrap(),
                size.height.try_into().unwrap(),
            )
            .unwrap();
        let mut buf = self.surface.buffer_mut().unwrap();
        if buf.len() != image.pixels().len() {
            return;
        }
        for (target, pixel) in buf.iter_mut().zip(image.pixels()) {
            *target = u32::from_be_bytes([0, pixel.red(), pixel.green(), pixel.blue()]);
        }
        buf.present().unwrap();
    }
    fn dispatch(&mut self, event: Event) {
        self.instrument.input(event);
        self.window.request_redraw();
    }
    fn button(&mut self, source: Source, key: Option<Control>, state: ElementState) {
        match state {
            ElementState::Pressed if self.pressed.is_none() => {
                self.pressed = key.map(|k| Press::new(k, source, self.cursor, Instant::now()));
            }
            ElementState::Released if self.pressed.as_ref().is_some_and(|p| p.source == source) => {
                let p = self.pressed.take().unwrap();
                if source == Source::Mouse && p.control != Control::Wheel && key != Some(p.control)
                {
                    self.window.request_redraw();
                    return;
                }
                if let Some(event) = p.release(Instant::now()) {
                    self.dispatch(event);
                }
            }
            _ => return,
        }
        self.window.request_redraw();
    }
    fn key(&mut self, key: KeyCode, state: ElementState, repeat: bool) {
        use KeyCode::*;
        let down = state == ElementState::Pressed;
        match key {
            ArrowUp | ArrowLeft if down => self.dispatch(Event::Rotate(-1)),
            ArrowDown | ArrowRight if down => self.dispatch(Event::Rotate(1)),
            Escape | Backspace if down && !repeat => self.dispatch(Event::Back),
            Enter | NumpadEnter => self.button(Source::Key(key), Some(Control::Wheel), state),
            Space => self.button(Source::Key(key), Some(Control::Play), state),
            BracketLeft => self.button(Source::Key(key), Some(Control::Previous), state),
            BracketRight => self.button(Source::Key(key), Some(Control::Next), state),
            _ => (),
        }
    }
    fn tick(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.last_tick).as_millis() as u64;
        self.last_tick += Duration::from_millis(elapsed);
        let ui = &mut self.instrument.ui;
        if ui
            .next_change_ms()
            .is_some_and(|ms| elapsed >= u64::from(ms))
        {
            self.window.request_redraw();
        }
        ui.tick(elapsed.min(u64::from(u32::MAX)) as u32);
        if let Some(event) = self.pressed.as_mut().and_then(|p| p.hold(now)) {
            self.dispatch(event);
        }
    }
    fn wait(&self) -> ControlFlow {
        let screen = self
            .instrument
            .ui
            .next_change_ms()
            .map(|ms| self.last_tick + Duration::from_millis(u64::from(ms)));
        let button = self.pressed.as_ref().and_then(Press::deadline);
        screen
            .into_iter()
            .chain(button)
            .min()
            .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
    }
}

#[derive(Default)]
struct App(Option<Desktop>);
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.0.get_or_insert_with(|| Desktop::new(el));
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(d) = &mut self.0 {
            d.tick(Instant::now());
            el.set_control_flow(d.wait());
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(d) = &mut self.0 else { return };
        d.tick(Instant::now());
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => d.draw(),
            WindowEvent::Resized(_) => d.window.request_redraw(),
            WindowEvent::Focused(false) => {
                d.pressed = None;
                d.scroll = 0.;
                d.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                d.cursor = position.to_logical::<f32>(d.window.scale_factor()).into();
                let (x, y) = d.cursor;
                d.window.set_cursor(match panel::hit(x, y) {
                    Some(Control::Wheel) => CursorIcon::Grab,
                    Some(_) => CursorIcon::Pointer,
                    None => CursorIcon::Default,
                });
                if let Some(e) = d.pressed.as_mut().and_then(|p| p.drag(d.cursor)) {
                    d.dispatch(e);
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                d.button(Source::Mouse, panel::hit(d.cursor.0, d.cursor.1), state);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                if phase == TouchPhase::Started {
                    d.scroll = 0.;
                }
                let steps = match delta {
                    MouseScrollDelta::PixelDelta(p) => {
                        -p.to_logical::<f32>(d.window.scale_factor()).y / 32.
                    }
                    MouseScrollDelta::LineDelta(_, y) => -y,
                };
                if let Some(e) = input::accumulate(&mut d.scroll, steps) {
                    d.dispatch(e);
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    d.key(code, event.state, event.repeat);
                }
            }
            _ => (),
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let Some(mode) = args.next() else {
        return Ok(EventLoop::new()?.run_app(&mut App::default())?);
    };
    if mode != "--snapshot" && mode != "--oled" {
        return Err("usage: echolab-sim [--snapshot|--oled PATH.png [select|back|prev|next|play|SIGNED_STEPS|wait=MS]...]".into());
    }
    let path = args.next().ok_or("missing output PNG path")?;
    let mut instrument = Instrument::default();
    for action in args {
        instrument.input(match action.as_str() {
            "select" => Event::Select,
            "back" => Event::Back,
            "prev" => Event::Previous,
            "next" => Event::Next,
            "play" => Event::Play,
            a if a.starts_with("wait=") => {
                instrument.ui.tick(a[5..].parse()?);
                continue;
            }
            n => Event::Rotate(n.parse()?),
        });
    }
    let frame = instrument.frame();
    let image = if mode == "--snapshot" {
        Panel::new(2).draw(&frame, instrument.steps, None)
    } else {
        let mut img = tiny_skia::Pixmap::new(128, 32).unwrap();
        for (i, p) in img.data_mut().chunks_exact_mut(4).enumerate() {
            let v = if frame.pixel(i % 128, i / 128) {
                255
            } else {
                0
            };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        img
    };
    image.save_png(path)?;
    Ok(())
}
