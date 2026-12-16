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
    dpi::LogicalSize,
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
    cursor: (f32, f32),
    pressed: Option<Press>,
    scroll: f32,
    modified: bool,
    instrument: Instrument<DesktopSound, echolab_sim::MusicAudio>,
    last_tick: Instant,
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
            cursor: (0., 0.),
            pressed: None,
            scroll: 0.,
            modified: false,
            instrument: Instrument::default(),
            last_tick: Instant::now(),
        }
    }
    fn draw(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let view = Viewport::new(size.width, size.height);
        let scale = view.scale();
        if scale != self.scale {
            self.panel = Panel::new(scale, self.panel.orientation());
            self.scale = scale;
        }
        let image = self.panel.draw(
            &self.instrument.frame(),
            self.instrument.state(),
            self.instrument.steps,
            self.pressed.as_ref().map(|p| p.control),
            self.instrument.ui.music_selected(),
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
    fn hovered(&self) -> Option<Control> {
        self.panel
            .orientation()
            .hit(self.cursor.0, self.cursor.1)
            .filter(|key| *key != Control::Export || !self.instrument.ui.music_selected())
    }
    fn update_cursor(&self) {
        self.window.set_cursor(match self.hovered() {
            Some(Control::Wheel) => CursorIcon::Grab,
            Some(_) => CursorIcon::Pointer,
            None => CursorIcon::Default,
        });
    }
    fn dispatch(&mut self, event: Event) {
        self.instrument.input(event);
        self.window.request_redraw();
    }
    fn button(&mut self, source: Source, key: Option<Control>, state: ElementState) {
        match state {
            // Stop or pause on press so a late release cannot restart playback.
            ElementState::Pressed
                if key == Some(Control::Play) && self.instrument.state() == State::Playing =>
            {
                self.pressed = None;
                self.instrument.input(Event::Play);
            }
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
        if down && self.modified && matches!(key, KeyW | Space) {
            return;
        }
        match key {
            KeyR if down && !repeat && !self.modified => {
                let mut orientation = self.panel.orientation();
                orientation.toggle();
                self.pressed = None;
                self.scroll = 0.;
                self.panel = Panel::new(self.scale, orientation);
                self.update_cursor();
                self.window.request_redraw();
            }
            ArrowUp | ArrowLeft if down => self.dispatch(Event::Rotate(-1)),
            ArrowDown | ArrowRight if down => self.dispatch(Event::Rotate(1)),
            Escape | Backspace if down && !repeat => self.dispatch(Event::Back),
            Enter | NumpadEnter => self.button(Source::Key(key), Some(Control::Wheel), state),
            KeyW if !repeat => self.button(Source::Key(key), Some(Control::Export), state),
            Space if !repeat => self.button(Source::Key(key), Some(Control::Play), state),
            BracketLeft => self.button(Source::Key(key), Some(Control::Previous), state),
            BracketRight => self.button(Source::Key(key), Some(Control::Next), state),
            _ => (),
        }
    }
    fn tick(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.last_tick).as_millis() as u64;
        self.last_tick += Duration::from_millis(elapsed);
        if self.instrument.finished() {
            self.window.request_redraw();
        }
        let ui = &mut self.instrument.ui;
        if ui
            .next_change_ms()
            .is_some_and(|ms| elapsed >= u64::from(ms))
        {
            self.window.request_redraw();
        }
        self.instrument
            .tick(elapsed.min(u64::from(u32::MAX)) as u32);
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
        let audio = (self.instrument.state() == State::Playing)
            .then(|| self.last_tick + Duration::from_millis(40));
        screen
            .into_iter()
            .chain(audio)
            .chain(button)
            .min()
            .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
    }
}

#[derive(Default)]
struct App(Option<Desktop>, Option<PathBuf>);
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let d = self.0.get_or_insert_with(|| Desktop::new(el));
        if let Some(folder) = self.1.take() {
            d.instrument.load_music(folder);
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(d) = &mut self.0 {
            d.instrument.stop();
        }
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
            WindowEvent::CloseRequested => {
                d.instrument.stop();
                el.exit();
            }
            WindowEvent::DroppedFile(folder) => {
                d.pressed = None;
                d.instrument.load_music(folder);
                d.window.request_redraw();
            }
            WindowEvent::RedrawRequested => d.draw(),
            WindowEvent::Resized(_) => d.window.request_redraw(),
            WindowEvent::Focused(false) => {
                d.instrument.stop();
                d.pressed = None;
                d.scroll = 0.;
                d.modified = false;
                d.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let size = d.window.inner_size();
                d.cursor = Viewport::new(size.width, size.height).logical(position.x, position.y);
                d.update_cursor();
                if let Some(e) = d.pressed.as_mut().and_then(|p| p.drag(d.cursor)) {
                    d.dispatch(e);
                }
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                d.button(Source::Mouse, d.hovered(), state);
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                if d.hovered() != Some(Control::Wheel) {
                    d.scroll = 0.;
                    return;
                }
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
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                d.modified = state.super_key() || state.control_key() || state.alt_key();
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
mod tests {
    use super::*;
    use echolab::signal::Signal;
    use std::cell::Cell;

    struct MockSound {
        signal: Signal,
        active: Rc<Cell<bool>>,
        pitch: Cell<u32>,
    }
    impl Sound for MockSound {
        fn start(signal: Signal) -> Result<Self, String> {
            Ok(Self {
                signal,
                active: Rc::new(Cell::new(true)),
                pitch: Cell::new(440),
            })
        }
        fn retune(&self, hz: u32) {
            self.pitch.set(hz);
        }
        fn playing(&self) -> Result<bool, String> {
            Ok(self.active.get())
        }
        fn stop(&self) {
            self.active.set(false);
        }
    }

    #[test]
    fn only_explicit_play_starts_a_take_and_stop_does_not_restart() {
        use Event::*;
        let mut sim = Instrument::<MockSound>::default();
        assert_eq!(sim.player.state(), State::Stopped);
        for input in [Rotate(5), Select, Next] {
            sim.input(input);
            assert_eq!(sim.player.state(), State::Stopped);
        }
        for stop in [Play, Back, Rotate(-1)] {
            sim.input(Play);
            let Player::Playing(sound) = &sim.player else {
                panic!("no sound")
            };
            assert_eq!(sound.signal, Signal::Right);
            let active = sound.active.clone();
            assert!(!sim.player.finished());
            sim.input(stop);
            assert!(!active.get());
            assert_eq!(sim.player.state(), State::Stopped);
        }
    }

    #[test]
    fn live_tuning_keeps_the_original_stream_until_navigation() {
        use Event::*;
        for page in [vec![Select], vec![Rotate(2), Select, Select]] {
            let mut sim = Instrument::<MockSound>::default();
            for event in page {
                sim.input(event);
            }
            sim.input(Play);
            let Player::Playing(sound) = &sim.player else {
                panic!("no sound")
            };
            let initial = sound.active.clone();
            for (event, expected) in [
                (Rotate(1), 441),
                (Select, 441),
                (Rotate(1), 541),
                (Next, 1000),
            ] {
                sim.input(event);
                let Player::Playing(sound) = &sim.player else {
                    panic!("stopped")
                };
                assert!(Rc::ptr_eq(&initial, &sound.active));
                assert_eq!(sound.pitch.get(), expected);
            }
            sim.input(Back);
            assert!(!initial.get());
        }
    }

    #[test]
    fn wake_only_completion_and_missing_output() {
        use Event::*;
        let mut sim = Instrument::<MockSound>::default();
        for event in [Rotate(-1), Select, Rotate(1), Select] {
            sim.input(event);
        }
        sim.ui.tick(15_000);
        sim.input(Play);
        assert_eq!(sim.player.state(), State::Stopped);
        sim.input(Play);
        let Player::Playing(sound) = &sim.player else {
            panic!("no sound")
        };
        sound.active.set(false);
        assert!(sim.player.finished());
        assert_eq!(sim.player.state(), State::Stopped);
        assert!(!sim.player.finished());

        let mut silent = Instrument::<Silent>::default();
        silent.input(Play);
        assert_eq!(silent.player.state(), State::Failed);
        silent.input(Back);
        assert_eq!(silent.player.state(), State::Stopped);
    }

    #[test]
    fn mouse_controls_are_distinct() {
        for (left, right, event) in [
            ((293., 55.), (827., 349.), Event::Play),
            ((998., 412.), (998., 412.), Event::Export),
            ((416., 55.), (608., 349.), Event::Previous),
            ((512., 55.), (704., 349.), Event::Next),
            ((113., 202.), panel::CENTER, Event::Select),
        ] {
            for (orientation, pos) in [
                (Orientation::default(), left),
                (Orientation::WheelRight, right),
            ] {
                let key = orientation.hit(pos.0, pos.1).unwrap();
                let now = Instant::now();
                assert_eq!(
                    Press::new(key, Source::Mouse, pos, now).release(now),
                    Some(event)
                );
            }
        }
    }
}
