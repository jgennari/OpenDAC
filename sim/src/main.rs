#![forbid(unsafe_code)]
mod input;
mod library;
mod panel;
mod playback;
mod viewport;
mod wav;
use viewport::Viewport;

use echolab::ui::{Event, Framebuffer, Transport, Ui};
use input::{Press, Source};
use library::{Library, MusicOutput, Preview};
use panel::{Control, HEIGHT, Orientation, Panel, WIDTH};
use playback::{DesktopSound, Player, Silent, Sound, State};
use softbuffer::{Context, Surface};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorIcon, Window, WindowId},
};

struct Instrument<S: Sound, M: MusicOutput = Preview> {
    library: Library,
    music: Option<M>,
    player: Player<S>,
    ui: Ui,
    steps: i32,
}
impl<S: Sound, M: MusicOutput> Default for Instrument<S, M> {
    fn default() -> Self {
        Self {
            library: Library::default(),
            music: None,
            player: Player::Stopped,
            ui: Ui::default(),
            steps: 0,
        }
    }
}

impl<S: Sound, M: MusicOutput> Instrument<S, M> {
    fn load_music(&mut self, folder: PathBuf) {
        self.stop();
        self.library.load(folder, &mut self.ui);
    }

    fn stop(&mut self) {
        self.player.stop();
        if self.music.take().is_some() {
            self.ui.music_status(Transport::Ready);
        }
    }

    fn state(&self) -> State {
        match self.ui.transport() {
            Some(Transport::Playing) => State::Playing,
            Some(Transport::Paused) => State::Paused,
            Some(Transport::Failed) => State::Failed,
            _ => self.player.state(),
        }
    }

    fn tick(&mut self, elapsed_ms: u32) {
        self.ui.tick(elapsed_ms);
        if self.ui.asleep() {
            self.stop();
        }
    }

    fn finished(&mut self) -> bool {
        if self.ui.transport() != Some(Transport::Playing) {
            return self.player.finished();
        }
        let Some(audio) = &self.music else {
            return false;
        };
        let status = match audio.running() {
            Ok(true) => return false,
            Ok(false) => Transport::Finished,
            Err(e) => {
                eprintln!("Music output failed: {e}");
                Transport::Failed
            }
        };
        self.music = None;
        self.ui.music_status(status);
        true
    }

    fn input(&mut self, event: Event) {
        if let Event::Rotate(n) = event {
            self.steps = self.steps.wrapping_add(n);
        }
        let event = self.ui.rocker_event(event);
        let tuning = self.ui.tunes_in_place(event);
        self.ui.input(event);
        if tuning {
            if let Player::Playing(sound) = &self.player {
                sound.retune(self.ui.hz());
            }
        } else if !matches!(event, Event::Play | Event::Export | Event::Rotate(0)) {
            self.player.stop();
        }
        if let Some(command) = self.ui.take_music() {
            self.library.execute(command, &mut self.music, &mut self.ui);
        }
        if let Some(signal) = self.ui.take_play() {
            self.player.toggle(signal);
        }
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
        self.ui
            .render_with_title(&mut frame, &self.library.name(self.ui.music_index()));
        frame
    }
}

struct Desktop {
    window: Rc<Window>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    panel: Panel,
    scale: u32,
    input: DesktopInput<DesktopSound, echolab_sim::MusicAudio>,
}
impl Desktop {
    fn new(el: &ActiveEventLoop) -> Self {
        let attrs = Window::default_attributes()
            .with_title("EchoLab — Desktop Simulator")
            .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
            .with_min_inner_size(LogicalSize::new(WIDTH / 2, HEIGHT / 2))
            .with_resizable(true);
        let window = Rc::new(el.create_window(attrs).unwrap());
        let context = Context::new(window.clone()).unwrap();
        let surface = Surface::new(&context, window.clone()).unwrap();
        let scale = window.scale_factor().round() as u32;
        let panel = Panel::new(scale, Orientation::default());
        Self {
            window,
            surface,
            scale,
            panel,
            input: DesktopInput::new(Instant::now()),
        }
    }
    fn draw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let view = Viewport::new(size.width, size.height);
        let scale = view.scale();
        if scale != self.scale || self.panel.orientation() != self.input.orientation {
            self.panel = Panel::new(scale, self.input.orientation);
            self.scale = scale;
        }
        let image = self.panel.draw(
            &self.input.instrument.frame(),
            self.input.instrument.state(),
            self.input.instrument.steps,
            self.input.pressed.as_ref().map(|p| p.control),
            self.input.instrument.ui.music_selected(),
        );
        self.surface
            .resize(
                size.width.try_into().unwrap(),
                size.height.try_into().unwrap(),
            )
            .unwrap();
        let mut buf = self.surface.buffer_mut().unwrap();
        view.paint(&image, &mut buf);
        buf.present().unwrap();
    }
}

#[derive(Default)]
struct WindowResponse {
    redraw: bool,
    cursor: Option<CursorIcon>,
    draw: bool,
    exit: bool,
}

struct DesktopInput<S: Sound, M: MusicOutput = Preview> {
    orientation: Orientation,
    cursor: (f32, f32),
    pressed: Option<Press>,
    scroll: f32,
    modified: bool,
    instrument: Instrument<S, M>,
    last_tick: Instant,
}

impl<S: Sound, M: MusicOutput> DesktopInput<S, M> {
    fn new(now: Instant) -> Self {
        Self {
            orientation: Orientation::default(),
            cursor: (0., 0.),
            pressed: None,
            scroll: 0.,
            modified: false,
            instrument: Instrument::default(),
            last_tick: now,
        }
    }
    fn hovered(&self) -> Option<Control> {
        self.orientation
            .hit(self.cursor.0, self.cursor.1)
            .filter(|key| *key != Control::Export || !self.instrument.ui.music_selected())
    }
    fn cursor_icon(&self) -> CursorIcon {
        match self.hovered() {
            Some(Control::Wheel) => CursorIcon::Grab,
            Some(_) => CursorIcon::Pointer,
            None => CursorIcon::Default,
        }
    }
    fn button(
        &mut self,
        source: Source,
        key: Option<Control>,
        state: ElementState,
        now: Instant,
    ) -> bool {
        match state {
            // Stop or pause on press so a late release cannot restart playback.
            ElementState::Pressed
                if key == Some(Control::Play) && self.instrument.state() == State::Playing =>
            {
                self.pressed = None;
                self.instrument.input(Event::Play);
            }
            ElementState::Pressed if self.pressed.is_none() => {
                self.pressed = key.map(|k| Press::new(k, source, self.cursor, now));
            }
            ElementState::Released if self.pressed.as_ref().is_some_and(|p| p.source == source) => {
                let p = self.pressed.take().unwrap();
                if source == Source::Mouse && p.control != Control::Wheel && key != Some(p.control)
                {
                    return true;
                }
                if let Some(event) = p.release(now) {
                    self.instrument.input(event);
                }
            }
            _ => return false,
        }
        true
    }
    fn key(
        &mut self,
        physical_key: PhysicalKey,
        state: ElementState,
        repeat: bool,
        is_synthetic: bool,
        now: Instant,
        response: &mut WindowResponse,
    ) {
        let PhysicalKey::Code(key) = physical_key else {
            return;
        };
        if is_synthetic {
            return;
        }
        use KeyCode::*;
        let down = state == ElementState::Pressed;
        if down && self.modified && matches!(key, KeyW | Space) {
            return;
        }
        let event = match key {
            KeyR if down && !repeat && !self.modified => {
                self.orientation.toggle();
                self.pressed = None;
                self.scroll = 0.;
                response.cursor = Some(self.cursor_icon());
                response.redraw = true;
                return;
            }
            ArrowUp | ArrowLeft if down => Event::Rotate(-1),
            ArrowDown | ArrowRight if down => Event::Rotate(1),
            Escape | Backspace if down && !repeat => Event::Back,
            _ => {
                if repeat {
                    return;
                }
                let control = match key {
                    Enter | NumpadEnter => Control::Wheel,
                    KeyW => Control::Export,
                    Space => Control::Play,
                    BracketLeft => Control::Previous,
                    BracketRight => Control::Next,
                    _ => return,
                };
                response.redraw |= self.button(Source::Key(key), Some(control), state, now);
                return;
            }
        };
        self.instrument.input(event);
        response.redraw = true;
    }
    fn tick(&mut self, now: Instant) -> bool {
        let elapsed = now.duration_since(self.last_tick).as_millis() as u64;
        self.last_tick += Duration::from_millis(elapsed);
        let mut redraw = self.instrument.finished();
        let ui = &mut self.instrument.ui;
        if ui
            .next_change_ms()
            .is_some_and(|ms| elapsed >= u64::from(ms))
        {
            redraw = true;
        }
        self.instrument
            .tick(elapsed.min(u64::from(u32::MAX)) as u32);
        if let Some(event) = self.pressed.as_mut().and_then(|p| p.hold(now)) {
            self.instrument.input(event);
            redraw = true;
        }
        redraw
    }
    fn wait(&self) -> ControlFlow {
        let screen = self
            .instrument
            .ui
            .next_change_ms()
            .map(|ms| self.last_tick + Duration::from_millis(u64::from(ms)));
        let button = self.pressed.as_ref().and_then(Press::deadline);
        let audio = (self.instrument.state() == State::Playing)
            .then(|| self.last_tick + Duration::from_millis(40));
        screen
            .into_iter()
            .chain(audio)
            .chain(button)
            .min()
            .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
    }
    fn window_event(
        &mut self,
        event: WindowEvent,
        now: Instant,
        window_size: impl FnOnce() -> PhysicalSize<u32>,
        scale_factor: impl FnOnce() -> f64,
    ) -> WindowResponse {
        let mut response = WindowResponse {
            redraw: self.tick(now),
            ..WindowResponse::default()
        };
        match event {
            WindowEvent::CloseRequested => {
                self.instrument.stop();
                response.exit = true;
            }
            WindowEvent::DroppedFile(folder) => {
                self.pressed = None;
                self.instrument.load_music(folder);
                response.redraw = true;
            }
            WindowEvent::RedrawRequested => response.draw = true,
            WindowEvent::Resized(_) => response.redraw = true,
            WindowEvent::Focused(false) => {
                self.instrument.stop();
                self.pressed = None;
                self.scroll = 0.;
                self.modified = false;
                response.redraw = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let size = window_size();
                self.cursor =
                    Viewport::new(size.width, size.height).logical(position.x, position.y);
                response.cursor = Some(self.cursor_icon());
                if let Some(e) = self.pressed.as_mut().and_then(|p| p.drag(self.cursor)) {
                    self.instrument.input(e);
                    response.redraw = true;
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                response.redraw |= self.button(Source::Mouse, self.hovered(), state, now);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                if self.hovered() != Some(Control::Wheel) {
                    self.scroll = 0.;
                    return response;
                }
                if phase == TouchPhase::Started {
                    self.scroll = 0.;
                }
                let steps = match delta {
                    MouseScrollDelta::PixelDelta(p) => -p.to_logical::<f32>(scale_factor()).y / 32.,
                    MouseScrollDelta::LineDelta(_, y) => -y,
                };
                if let Some(e) = input::accumulate(&mut self.scroll, steps) {
                    self.instrument.input(e);
                    response.redraw = true;
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.modified = state.super_key() || state.control_key() || state.alt_key();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                self.key(
                    event.physical_key,
                    event.state,
                    event.repeat,
                    is_synthetic,
                    now,
                    &mut response,
                );
            }
            _ => (),
        }
        response
    }
}

#[derive(Default)]
struct App(Option<Desktop>, Option<PathBuf>);
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let d = self.0.get_or_insert_with(|| Desktop::new(el));
        if let Some(folder) = self.1.take() {
            d.input.instrument.load_music(folder);
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(d) = &mut self.0 {
            d.input.instrument.stop();
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(d) = &mut self.0 {
            if d.input.tick(Instant::now()) {
                d.window.request_redraw();
            }
            el.set_control_flow(d.input.wait());
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(d) = &mut self.0 else { return };
        let response = d.input.window_event(
            event,
            Instant::now(),
            || d.window.inner_size(),
            || d.window.scale_factor(),
        );
        if response.redraw {
            d.window.request_redraw();
        }
        if let Some(cursor) = response.cursor {
            d.window.set_cursor(cursor);
        }
        if response.draw {
            d.draw();
        }
        if response.exit {
            el.exit();
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    let folder = if args.peek().is_some_and(|a| a == "--music") {
        args.next();
        Some(PathBuf::from(args.next().ok_or("missing music folder")?))
    } else {
        None
    };
    let Some(mode) = args.next() else {
        return Ok(EventLoop::new()?.run_app(&mut App(None, folder))?);
    };
    if mode != "--snapshot" && mode != "--oled" {
        return Err("usage: echolab-sim [--music FOLDER] [--snapshot|--oled PATH.png [select|back|prev|next|export|play|rotate|hello|SIGNED_STEPS|wait=MS]...]".into());
    }
    let path = args.next().ok_or("missing output PNG path")?;
    let mut instrument = Instrument::<Silent>::default();
    if let Some(folder) = folder {
        instrument.load_music(folder);
    }
    let mut orientation = Orientation::default();
    let mut hello = false;
    for action in args {
        instrument.input(match action.to_str().ok_or("invalid action")? {
            "play" if instrument.ui.music_selected() => Event::Play,
            "hello" => {
                hello = true;
                continue;
            }
            "rotate" => {
                orientation.toggle();
                continue;
            }
            "select" => Event::Select,
            "back" => Event::Back,
            "prev" => Event::Previous,
            "next" => Event::Next,
            "export" | "play" => Event::Export,
            a if a.starts_with("wait=") => {
                instrument.tick(a[5..].parse()?);
                continue;
            }
            n => Event::Rotate(n.parse()?),
        });
    }
    let frame = if hello {
        Framebuffer::hello()
    } else {
        instrument.frame()
    };
    let image = if mode == "--snapshot" {
        Panel::new(2, orientation).draw(
            &frame,
            instrument.state(),
            instrument.steps,
            None,
            instrument.ui.music_selected(),
        )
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

#[cfg(test)]
mod tests;
