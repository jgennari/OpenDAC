#![deny(unsafe_code)]
mod firmware_ui;
mod input;
mod library;
mod live;
#[cfg(target_os = "macos")]
mod macos_window;
mod nano_sound;
mod panel;
mod playback;
mod viewport;
#[cfg(not(target_arch = "wasm32"))]
mod wav;
#[cfg(target_arch = "wasm32")]
mod web_shell;
use viewport::Viewport;

use echolab::signal::{BENCH_DURATION_MS, Signal};
use echolab::ui::{Event, Framebuffer, Transport, Ui, UsbStatus};
use firmware_ui::Firmware;
use input::{Press, Source};
use library::{DesktopOutput, Library, MusicOutput, Preview};
use panel::{Control, Loader, Orientation, Panel, Target, TargetHit, target_hit};
#[cfg(not(target_arch = "wasm32"))]
use panel::{HEIGHT, WIDTH};
#[cfg(not(target_arch = "wasm32"))]
use playback::Silent;
use playback::{DesktopSound, Player, Sound, State};
use softbuffer::{Context, Surface};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::rc::Rc;
use web_time::{Duration, Instant};
#[cfg(not(target_arch = "wasm32"))]
use winit::dpi::LogicalSize;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorIcon, Window, WindowId},
};

const DEVICE_POLL_INTERVAL: Duration = Duration::from_millis(500);
const LIVE_POLL_INTERVAL: Duration = Duration::from_millis(32);

trait LiveTransport {
    fn send(&mut self, event: Event);
    fn request_loader(&mut self) -> bool;
    fn poll(&mut self) -> Option<Framebuffer>;
    fn status(&self) -> &str;
    fn connected(&self) -> bool;
}

impl LiveTransport for live::Live {
    fn send(&mut self, event: Event) {
        self.send(event);
    }
    fn request_loader(&mut self) -> bool {
        live::Live::request_loader(self)
    }
    fn poll(&mut self) -> Option<Framebuffer> {
        self.poll()
    }
    fn status(&self) -> &str {
        self.status()
    }
    fn connected(&self) -> bool {
        self.connected()
    }
}

struct LiveSession {
    transport: Box<dyn LiveTransport>,
    frame: Framebuffer,
    status: String,
    connected: bool,
    loader: Loader,
    next_poll: Instant,
    steps: i32,
}

impl LiveSession {
    fn new(transport: Box<dyn LiveTransport>, now: Instant) -> Self {
        Self {
            status: transport.status().to_owned(),
            connected: transport.connected(),
            loader: Loader::Ready,
            transport,
            frame: Framebuffer::default(),
            next_poll: now,
            steps: 0,
        }
    }

    fn poll(&mut self, now: Instant) -> bool {
        if now < self.next_poll {
            return false;
        }
        self.next_poll = now + LIVE_POLL_INTERVAL;
        let frame = self.transport.poll();
        let connected = self.transport.connected();
        let mut changed = self.connected != connected;
        self.connected = connected;
        let status = self.transport.status();
        if self.status != status {
            self.status = status.to_owned();
            changed = true;
        }
        if !connected {
            self.loader = Loader::Ready;
            self.frame = Framebuffer::default();
            self.steps = 0;
        } else if let Some(frame) = frame {
            changed |= self.frame != frame;
            self.frame = frame;
        }
        changed
    }

    fn loader_click(&mut self, control: Control) {
        if !self.connected || !self.transport.connected() {
            self.loader = Loader::Ready;
            return;
        }
        self.loader = match (self.loader, control) {
            (Loader::Ready | Loader::QueueFailed, Control::BootLoader) => Loader::Confirming,
            (Loader::Confirming, Control::CancelLoader) => Loader::Ready,
            (Loader::Confirming, Control::BootLoader) => {
                if self.transport.request_loader() {
                    Loader::Requested
                } else {
                    Loader::QueueFailed
                }
            }
            (loader, _) => loader,
        };
    }
}

struct BenchPlayback {
    started: Instant,
    elapsed_ms: u32,
}

struct Instrument<S: Sound, M: MusicOutput = Preview> {
    library: Library,
    #[cfg(not(target_arch = "wasm32"))]
    standalone: bool,
    music: Option<M>,
    player: Player<S>,
    ui: Ui,
    steps: i32,
    bench_playback: Option<BenchPlayback>,
}
impl<S: Sound, M: MusicOutput> Default for Instrument<S, M> {
    fn default() -> Self {
        let ui = {
            let mut ui = Ui::default();
            ui.enable_usb();
            #[cfg(not(target_arch = "wasm32"))]
            {
                // Keep Sine Tone highlighted at native diagnostic startup.
                ui.input(Event::Rotate(1));
                ui.input(Event::Select);
            }
            #[cfg(target_arch = "wasm32")]
            ui.enable_music();
            ui
        };
        Self {
            library: Library::default(),
            #[cfg(not(target_arch = "wasm32"))]
            standalone: false,
            music: None,
            player: Player::Stopped,
            ui,
            steps: 0,
            bench_playback: None,
        }
    }
}

impl<S: Sound, M: MusicOutput> Instrument<S, M> {
    #[cfg(not(target_arch = "wasm32"))]
    fn standalone(&mut self) {
        self.ui = Ui::standalone();
        self.ui.enable_usb();
        self.standalone = true;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_music(&mut self, folder: PathBuf) {
        self.stop();
        if !self.standalone {
            self.standalone();
        }
        self.library.load(folder, &mut self.ui);
        self.drain_music();
    }

    fn stop_signal(&mut self) {
        self.player.stop();
        self.bench_playback = None;
        self.ui.clear_bench_elapsed();
    }

    fn stop(&mut self) {
        self.stop_signal();
        if matches!(
            self.ui.transport(),
            Some(Transport::Playing | Transport::Paused)
        ) {
            self.ui.music_status(Transport::Ready);
        }
        self.music = None;
    }

    fn state(&self) -> State {
        if !self.ui.music_selected() && self.player.state() != State::Stopped {
            return self.player.state();
        }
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

    fn refresh_playback(&mut self, now: Instant) -> bool {
        let finished = self.finished();
        let music_changed = self
            .music
            .as_ref()
            .and_then(MusicOutput::progress)
            .is_some_and(|(elapsed, duration)| self.ui.set_music_progress(elapsed, duration));
        let Some(bench) = &mut self.bench_playback else {
            return finished || music_changed;
        };
        if finished {
            self.bench_playback = None;
            if self.player.state() == State::Stopped {
                self.ui.set_bench_elapsed(BENCH_DURATION_MS);
            } else {
                self.ui.clear_bench_elapsed();
            }
            return true;
        }

        // Keep the OLED running until the output queue confirms completion.
        let elapsed_ms = now.saturating_duration_since(bench.started).as_millis();
        let elapsed_ms = elapsed_ms.min(u128::from(BENCH_DURATION_MS - 1)) as u32;
        if elapsed_ms / 100 == bench.elapsed_ms / 100 {
            return false;
        }
        bench.elapsed_ms = elapsed_ms;
        self.ui.set_bench_elapsed(elapsed_ms);
        true
    }

    fn finished(&mut self) -> bool {
        let Some(audio) = &mut self.music else {
            return self.player.finished();
        };
        let playing = self.ui.transport() == Some(Transport::Playing);
        let status = match audio
            .service()
            .and_then(|()| if playing { audio.running() } else { Ok(true) })
        {
            Ok(true) => return self.player.finished(),
            Ok(false) => Transport::Finished,
            Err(e) => {
                eprintln!("Music output failed: {e}");
                Transport::Failed
            }
        };
        self.music = None;
        self.ui.music_status(status);
        self.drain_music();
        true
    }

    fn drain_music(&mut self) {
        while let Some(command) = self.ui.take_music() {
            self.library.execute(command, &mut self.music, &mut self.ui);
        }
        while let Some(command) = self.ui.take_library() {
            self.library.navigate(command, &mut self.ui);
        }
        if let Some(audio) = &mut self.music {
            audio.set_volume(self.ui.music_volume());
        }
    }

    fn poll_library(&mut self) -> bool {
        let changed = self.library.poll(&mut self.ui);
        self.drain_music();
        changed
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn settle_library(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.library.scan_pending() && Instant::now() < deadline {
            self.poll_library();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[cfg(test)]
    fn input(&mut self, event: Event) {
        self.input_at(event, Instant::now());
    }

    fn input_at(&mut self, event: Event, now: Instant) {
        if let Event::Rotate(n) = event {
            self.steps = self.steps.wrapping_add(n);
        }
        let event = self.ui.rocker_event(event);
        let tuning = self.ui.tunes_in_place(event);
        self.library.before_input(event, &self.ui);
        self.ui.input(event);
        if let Some(mode) = self.ui.take_usb_request() {
            self.ui.set_usb_status(mode, UsbStatus::DeviceOnly);
        }
        if tuning {
            if let Player::Playing(sound) = &self.player {
                sound.retune(self.ui.hz());
            }
        } else if !matches!(event, Event::Play | Event::Export | Event::Rotate(0)) {
            self.stop_signal();
        }
        self.drain_music();
        #[cfg(target_arch = "wasm32")]
        if self.ui.take_export().is_some() {
            self.ui.export_result(false);
        }
        if let Some(signal) = self.ui.take_play() {
            self.music = None;
            self.ui.music_status(Transport::Ready);
            self.player.toggle(signal);
            self.bench_playback = (signal == Signal::BenchTest
                && self.player.state() == State::Playing)
                .then_some(BenchPlayback {
                    started: now,
                    elapsed_ms: 0,
                });
            if self.bench_playback.is_some() {
                self.ui.set_bench_elapsed(0);
            } else {
                self.ui.clear_bench_elapsed();
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export_pending(&mut self) {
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
            .render_with_title(&mut frame, &self.library.title(&self.ui));
        frame
    }
}

struct Desktop {
    window: Rc<Window>,
    image: Option<tiny_skia::Pixmap>,
    #[cfg(target_os = "macos")]
    resize: macos_window::Resize,
    #[cfg(target_os = "macos")]
    _aspect_delegate: objc2::rc::Retained<macos_window::AspectDelegate>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    panel: Panel,
    scale: u32,
    input: DesktopInput<DesktopSound, DesktopOutput>,
}
impl Desktop {
    fn new(el: &ActiveEventLoop) -> Self {
        #[cfg(target_arch = "wasm32")]
        let attrs = web_shell::window_attributes();
        #[cfg(not(target_arch = "wasm32"))]
        let attrs = Window::default_attributes()
            .with_title("OpenDAC")
            .with_inner_size(LogicalSize::new(WIDTH, HEIGHT))
            .with_min_inner_size(LogicalSize::new(WIDTH / 2, HEIGHT / 2))
            .with_resizable(true);
        let window = Rc::new(el.create_window(attrs).unwrap());
        #[cfg(target_os = "macos")]
        let aspect_delegate = macos_window::install(&window);
        let context = Context::new(window.clone()).unwrap();
        let surface = Surface::new(&context, window.clone()).unwrap();
        // Keep a stable backing resolution across a resize. Rebuilding the
        // chassis and rasterizing fonts at each scale boundary stalls live drags.
        let scale = (window.scale_factor().round() as u32).clamp(2, 3);
        let panel = Panel::new(scale, Orientation::default());
        Self {
            image: None,
            #[cfg(target_os = "macos")]
            resize: macos_window::Resize::new(window.inner_size()),
            #[cfg(target_os = "macos")]
            _aspect_delegate: aspect_delegate,
            window,
            surface,
            scale,
            panel,
            input: DesktopInput::new(Instant::now()),
        }
    }
    fn size(window: &Window) -> PhysicalSize<u32> {
        #[cfg(target_arch = "wasm32")]
        return web_shell::canvas_size(window);
        #[cfg(not(target_arch = "wasm32"))]
        window.inner_size()
    }

    fn draw(&mut self) {
        let size = Self::size(&self.window);
        if size.width == 0 || size.height == 0 {
            return;
        }
        let view = Viewport::new(size.width, size.height);
        if self.panel.orientation() != self.input.orientation {
            self.panel = Panel::new(self.scale, self.input.orientation);
            self.image = None;
        }
        let image = self.image.get_or_insert_with(|| {
            let pressed = self.input.pressed.as_ref().map(|p| p.control);
            let image = if let Some(live) = &self.input.live {
                self.panel.draw_live(
                    &live.frame,
                    live.steps,
                    pressed,
                    live.connected,
                    live.loader,
                )
            } else if let Some(guest) = &self.input.firmware.running {
                self.panel
                    .draw_live(&guest.frame, guest.steps, pressed, false, Loader::Ready)
            } else {
                let instrument = &self.input.instrument;
                self.panel.draw(
                    &instrument.frame(),
                    instrument.state(),
                    instrument.steps,
                    pressed,
                    instrument.ui.music_selected(),
                )
            };
            self.panel.draw_target(image, self.input.target())
        });
        self.surface
            .resize(
                size.width.try_into().unwrap(),
                size.height.try_into().unwrap(),
            )
            .unwrap();
        let mut buf = self.surface.buffer_mut().unwrap();
        view.paint(image, &mut buf);
        buf.present().unwrap();
    }
    fn redraw(&mut self) {
        self.image = None;
        let firmware_status = self.input.firmware.status();
        let live_status = self.input.live.as_ref().map(|live| live.status.as_str());
        let library_status = self.input.instrument.library.host_status();
        let status = firmware_status
            .as_deref()
            .or(live_status)
            .or(library_status.as_deref());
        let title = status.map_or_else(
            || "OpenDAC".to_owned(),
            |status| format!("OpenDAC — {status}"),
        );
        if self.window.title() != title {
            self.window.set_title(&title);
        }
        #[cfg(target_arch = "wasm32")]
        web_shell::show_status(
            live_status,
            firmware_status.as_deref(),
            self.input.firmware.active_index(),
        );
        self.window.request_redraw();
    }
}

#[derive(Default)]
struct WindowResponse {
    redraw: bool,
    cursor: Option<CursorIcon>,
    draw: bool,
    exit: bool,
    open_live: bool,
}

struct DesktopInput<S: Sound, M: MusicOutput = Preview> {
    orientation: Orientation,
    cursor: (f32, f32),
    pressed: Option<Press>,
    scroll: f32,
    modified: bool,
    instrument: Instrument<S, M>,
    live: Option<LiveSession>,
    firmware: Firmware,
    last_tick: Instant,
    device_available: bool,
    next_device_poll: Instant,
    target_open: bool,
    target_pressed: Option<TargetHit>,
    #[cfg(target_arch = "wasm32")]
    touch_id: Option<u64>,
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
            live: None,
            firmware: Firmware::default(),
            last_tick: now,
            device_available: false,
            next_device_poll: now,
            target_open: false,
            target_pressed: None,
            #[cfg(target_arch = "wasm32")]
            touch_id: None,
        }
    }
    fn enter_live(&mut self, transport: Box<dyn LiveTransport>, now: Instant) {
        self.instrument.stop();
        self.firmware.leave();
        self.live = Some(LiveSession::new(transport, now));
        self.target_open = false;
        self.cancel_gesture();
    }
    fn firmware_selected(&mut self) {
        self.instrument.stop();
        self.live = None;
        self.target_open = false;
        self.cancel_gesture();
    }
    fn return_to_simulator(&mut self, now: Instant) {
        self.live = None;
        self.firmware.leave();
        self.last_tick = now;
        self.next_device_poll = now;
        self.target_open = false;
        self.cancel_gesture();
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn start_firmware(&mut self, images: &[PathBuf], sd: &[PathBuf], now: Instant) {
        if !sd.is_empty() {
            self.load_firmware_media(sd, false, now);
        }
        for path in images {
            self.load_firmware_path(path, now);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn load_firmware_path(&mut self, path: &std::path::Path, now: Instant) {
        if !firmware_ui::local::is_image(path) {
            self.firmware.fail(format!(
                "{}: expected .elf, .bin, .candidate or menu",
                path.display()
            ));
            return;
        }
        match std::fs::read(path) {
            Ok(bytes) => {
                let name = path.display().to_string();
                if self.firmware.add(name, bytes, now) {
                    self.firmware_selected();
                }
            }
            Err(error) => self.firmware.fail(format!("{}: {error}", path.display())),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn load_firmware_media(&mut self, paths: &[PathBuf], append: bool, now: Instant) {
        let result = match firmware_ui::local::read_media(paths) {
            Ok(media) if append => self.firmware.add_media(media, now),
            Ok(media) => self.firmware.mount(media, now),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) if self.firmware.running.is_some() => self.cancel_gesture(),
            Ok(()) => {}
            Err(error) => self
                .firmware
                .fail(format!("Could not mount virtual SD: {error}")),
        }
    }
    fn target(&self) -> Target {
        Target {
            live: self.live.is_some(),
            available: self.live.as_ref().map_or(
                self.firmware.running.is_none() && self.device_available,
                |live| live.connected,
            ),
            open: self.target_open,
        }
    }

    fn poll_device(&mut self, now: Instant, available: impl FnOnce() -> bool) -> bool {
        if self.live.is_some() || self.firmware.running.is_some() || now < self.next_device_poll {
            return false;
        }
        self.next_device_poll = now + DEVICE_POLL_INTERVAL;
        let previous = std::mem::replace(&mut self.device_available, available());
        if !self.device_available && self.target_pressed == Some(TargetHit::Nano) {
            self.target_pressed = None;
        }
        previous != self.device_available
    }

    fn target_button(
        &mut self,
        state: ElementState,
        now: Instant,
        response: &mut WindowResponse,
    ) -> bool {
        let hit = target_hit(self.cursor, self.target());
        match state {
            ElementState::Pressed if self.pressed.is_none() && hit.is_some() => {
                self.target_pressed = hit;
            }
            ElementState::Pressed if self.target_open => {
                self.target_open = false;
                self.cancel_gesture();
            }
            ElementState::Released if self.target_pressed.is_some() => {
                let pressed = self.target_pressed.take();
                if let Some(hit) = hit.filter(|&hit| Some(hit) == pressed) {
                    let was_open = self.target_open;
                    self.target_open = false;
                    match hit {
                        TargetHit::Toggle => {
                            self.cancel_loader();
                            self.cancel_gesture();
                            self.target_open = !was_open;
                        }
                        TargetHit::Simulator => self.return_to_simulator(now),
                        TargetHit::Nano if self.device_available && self.live.is_none() => {
                            response.open_live = true;
                        }
                        _ => {}
                    }
                }
            }
            _ => return false,
        }
        response.redraw = true;
        response.cursor = Some(self.cursor_icon());
        true
    }

    fn cancel_gesture(&mut self) {
        self.pressed = None;
        self.target_pressed = None;
        #[cfg(target_arch = "wasm32")]
        {
            self.touch_id = None;
        }
        self.scroll = 0.;
    }
    fn cancel_loader(&mut self) -> bool {
        if let Some(live) = &mut self.live
            && live.loader == Loader::Confirming
        {
            live.loader = Loader::Ready;
            self.cancel_gesture();
            return true;
        }
        false
    }
    fn controls_available(&self) -> bool {
        self.live.as_ref().is_none_or(|live| live.connected)
            && self
                .firmware
                .running
                .as_ref()
                .is_none_or(|guest| guest.deadline().is_some())
    }
    fn dispatch(&mut self, event: Event, now: Instant) {
        if let Some(live) = &mut self.live {
            if !live.connected || event == Event::Export {
                return;
            }
            if let Event::Rotate(steps) = event {
                live.steps = live.steps.wrapping_add(steps);
            }
            live.transport.send(event);
        } else if let Some(guest) = &mut self.firmware.running {
            guest.input(event);
        } else {
            self.instrument.input_at(event, now);
        }
    }
    fn hovered(&self) -> Option<Control> {
        if self.target_open || target_hit(self.cursor, self.target()).is_some() {
            return None;
        }
        if !cfg!(target_arch = "wasm32")
            && let Some(live) = &self.live
            && live.connected
            && let Some(control) = live.loader.hit(self.cursor)
        {
            return Some(control);
        }
        self.orientation
            .hit(self.cursor.0, self.cursor.1)
            .filter(|_| self.controls_available())
    }
    fn cursor_icon(&self) -> CursorIcon {
        if target_hit(self.cursor, self.target()).is_some() {
            return CursorIcon::Pointer;
        }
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
                if self.live.is_none()
                    && self.firmware.running.is_none()
                    && key == Some(Control::Play)
                    && self.instrument.state() == State::Playing =>
            {
                self.pressed = None;
                self.dispatch(Event::Play, now);
            }
            ElementState::Pressed if self.pressed.is_none() => {
                self.pressed = key
                    .filter(|_| self.controls_available())
                    .map(|control| Press::new(control, source, self.cursor, now));
            }
            ElementState::Released if self.pressed.as_ref().is_some_and(|p| p.source == source) => {
                let p = self.pressed.take().unwrap();
                if source == Source::Mouse && p.control != Control::Wheel && key != Some(p.control)
                {
                    return true;
                }
                if matches!(p.control, Control::BootLoader | Control::CancelLoader) {
                    if let Some(live) = &mut self.live {
                        live.loader_click(p.control);
                    }
                } else if let Some(event) = p.release(now) {
                    self.dispatch(event, now);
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
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(command) = input::firmware_key(key, down && !repeat && !self.modified) {
            match command {
                input::FirmwareKey::Latest => match firmware_ui::local::latest() {
                    Some(path) => self.load_firmware_path(&path, now),
                    None => self
                        .firmware
                        .fail("No local Nano menu build found. Drop a firmware file.".into()),
                },
                input::FirmwareKey::Next if self.firmware.next(now) => self.firmware_selected(),
                input::FirmwareKey::Next => {}
                input::FirmwareKey::Simulator => self.return_to_simulator(now),
            }
            response.redraw = true;
            response.cursor = Some(self.cursor_icon());
            return;
        }
        if self.target_open {
            if key == Escape && down && !repeat {
                self.target_open = false;
                self.cancel_gesture();
                response.redraw = true;
                response.cursor = Some(self.cursor_icon());
            }
            return;
        }
        if down && self.modified && (key == Space || cfg!(target_arch = "wasm32")) {
            return;
        }
        let event = match key {
            KeyR if down && !repeat && !self.modified => {
                self.orientation.toggle();
                self.cancel_gesture();
                response.cursor = Some(self.cursor_icon());
                response.redraw = true;
                return;
            }
            Escape if down && !repeat && self.cancel_loader() => {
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
                    Space => Control::Play,
                    BracketLeft => Control::Previous,
                    BracketRight => Control::Next,
                    _ => return,
                };
                response.redraw |= self.button(Source::Key(key), Some(control), state, now);
                return;
            }
        };
        self.dispatch(event, now);
        response.redraw = true;
    }
    fn tick(&mut self, now: Instant) -> bool {
        let mut redraw = if let Some(live) = &mut self.live {
            let was_connected = live.connected;
            let changed = live.poll(now);
            if was_connected != live.connected {
                self.cancel_gesture();
            }
            changed
        } else if self.firmware.running.is_some() {
            self.firmware.tick(now)
        } else {
            let elapsed = now.duration_since(self.last_tick).as_millis() as u64;
            self.last_tick += Duration::from_millis(elapsed);
            let changed = self
                .instrument
                .ui
                .next_change_ms()
                .is_some_and(|ms| elapsed >= u64::from(ms));
            self.instrument
                .tick(elapsed.min(u64::from(u32::MAX)) as u32);
            let scanned = self.instrument.poll_library();
            self.instrument.refresh_playback(now) || changed || scanned
        };
        if let Some(event) = self.pressed.as_mut().and_then(|p| p.hold(now)) {
            self.dispatch(event, now);
            redraw = true;
        }
        redraw
    }
    fn wait(&self) -> ControlFlow {
        let button = self.pressed.as_ref().and_then(Press::deadline);
        if let Some(live) = &self.live {
            let deadline = button.into_iter().fold(live.next_poll, Instant::min);
            return ControlFlow::WaitUntil(deadline);
        }
        if let Some(guest) = &self.firmware.running {
            return guest
                .deadline()
                .into_iter()
                .chain(button)
                .min()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        }
        let screen = self
            .instrument
            .ui
            .next_change_ms()
            .map(|ms| self.last_tick + Duration::from_millis(u64::from(ms)));
        let audio = (self.instrument.state() == State::Playing || self.instrument.music.is_some())
            .then(|| self.last_tick + Duration::from_millis(40));
        let scan = self
            .instrument
            .library
            .poll_interval_ms()
            .map(|ms| self.last_tick + Duration::from_millis(ms));
        screen
            .into_iter()
            .chain(scan)
            .chain(audio)
            .chain(button)
            .min()
            .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
    }
    fn pointer_moved(
        &mut self,
        position: winit::dpi::PhysicalPosition<f64>,
        size: PhysicalSize<u32>,
        now: Instant,
        response: &mut WindowResponse,
    ) {
        self.cursor = Viewport::new(size.width, size.height).logical(position.x, position.y);
        response.cursor = Some(self.cursor_icon());
        if let Some(event) = self
            .pressed
            .as_mut()
            .and_then(|press| press.drag(self.cursor))
        {
            self.dispatch(event, now);
            response.redraw = true;
        }
    }

    fn pointer_button(&mut self, state: ElementState, now: Instant, response: &mut WindowResponse) {
        if !self.target_button(state, now, response)
            && self.button(Source::Mouse, self.hovered(), state, now)
        {
            response.redraw = true;
            response.cursor = Some(self.cursor_icon());
        }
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
        if response.redraw && self.live.is_some() {
            response.cursor = Some(self.cursor_icon());
        }
        match event {
            WindowEvent::CloseRequested => {
                self.firmware.leave();
                if self.live.is_none() {
                    self.instrument.stop();
                }
                response.exit = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            WindowEvent::DroppedFile(path) if firmware_ui::local::is_image(&path) => {
                self.load_firmware_path(&path, now);
                response.redraw = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            WindowEvent::DroppedFile(path)
                if firmware_ui::local::is_audio(&path)
                    || (self.firmware.running.is_some() && path.is_dir()) =>
            {
                let append = !path.is_dir();
                self.load_firmware_media(&[path], append, now);
                response.redraw = true;
            }
            #[cfg(not(target_arch = "wasm32"))]
            WindowEvent::DroppedFile(folder)
                if self.live.is_none() && self.firmware.running.is_none() =>
            {
                self.target_open = false;
                self.cancel_gesture();
                self.instrument.load_music(folder);
                response.redraw = true;
            }
            WindowEvent::RedrawRequested => response.draw = true,
            WindowEvent::Focused(false) => {
                if let Some(guest) = &mut self.firmware.running {
                    guest.mute();
                }
                if self.live.is_none() {
                    self.instrument.stop();
                }
                self.cancel_gesture();
                self.cancel_loader();
                self.target_open = false;
                self.modified = false;
                response.redraw = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_moved(position, window_size(), now, &mut response);
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = (-1., -1.);
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => self.pointer_button(state, now, &mut response),
            #[cfg(target_arch = "wasm32")]
            WindowEvent::Touch(touch) => {
                if touch.phase == TouchPhase::Started && self.touch_id.is_none() {
                    self.touch_id = Some(touch.id);
                }
                if self.touch_id == Some(touch.id) {
                    match touch.phase {
                        TouchPhase::Started => {
                            self.pointer_moved(touch.location, window_size(), now, &mut response);
                            self.pointer_button(ElementState::Pressed, now, &mut response);
                        }
                        TouchPhase::Moved => {
                            self.pointer_moved(touch.location, window_size(), now, &mut response);
                        }
                        TouchPhase::Ended => {
                            self.touch_id = None;
                            self.pointer_moved(touch.location, window_size(), now, &mut response);
                            self.pointer_button(ElementState::Released, now, &mut response);
                        }
                        TouchPhase::Cancelled => {
                            self.cancel_gesture();
                            response.redraw = true;
                        }
                    }
                }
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
                    self.dispatch(e, now);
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

struct App {
    desktop: Option<Desktop>,
    #[cfg(not(target_arch = "wasm32"))]
    folder: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    start_live: bool,
    #[cfg(not(target_arch = "wasm32"))]
    diagnostics: bool,
    #[cfg(not(target_arch = "wasm32"))]
    firmware_paths: Vec<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    sd_paths: Vec<PathBuf>,
}
#[cfg(not(target_arch = "wasm32"))]
type AppEvent = ();
#[cfg(target_arch = "wasm32")]
use web_shell::AppEvent;

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let d = self.desktop.get_or_insert_with(|| {
            let mut desktop = Desktop::new(el);
            #[cfg(target_arch = "wasm32")]
            {
                let instrument = &mut desktop.input.instrument;
                instrument
                    .library
                    .load(library::web_root(), &mut instrument.ui);
            }
            #[cfg(not(target_arch = "wasm32"))]
            if !self.diagnostics {
                desktop.input.instrument.standalone();
            }
            desktop
        });
        #[cfg(not(target_arch = "wasm32"))]
        if std::mem::take(&mut self.start_live) {
            d.input
                .enter_live(Box::new(live::Live::new()), Instant::now());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(folder) = self.folder.take() {
            d.input.instrument.load_music(folder);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let sd_paths = std::mem::take(&mut self.sd_paths);
            let firmware_paths = std::mem::take(&mut self.firmware_paths);
            d.input
                .start_firmware(&firmware_paths, &sd_paths, Instant::now());
        }
        d.redraw();
    }
    #[cfg(target_arch = "wasm32")]
    fn user_event(&mut self, _: &ActiveEventLoop, command: AppEvent) {
        let Some(d) = &mut self.desktop else { return };
        let now = Instant::now();
        match command {
            AppEvent::Register(name, bytes) => {
                d.input.firmware.register(name, bytes);
            }
            AppEvent::Select(index) => {
                if d.input.firmware.select(index, now) {
                    d.input.firmware_selected();
                }
            }
            AppEvent::Mount(media) => {
                let result = d.input.firmware.mount(media, now);
                if result.is_ok() && d.input.firmware.running.is_some() {
                    d.input.cancel_gesture();
                }
                web_shell::show_sd_result(d.input.firmware.media_count(), result);
            }
            AppEvent::Simulator => d.input.return_to_simulator(now),
        }
        d.window.set_cursor(d.input.cursor_icon());
        d.redraw();
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(d) = &mut self.desktop {
            d.input.live = None;
            d.input.firmware.leave();
            d.input.instrument.stop();
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(d) = &mut self.desktop {
            let now = Instant::now();
            let device_changed = d.input.poll_device(now, live::device_available);
            if d.input.tick(now) || device_changed {
                d.redraw();
                d.window.set_cursor(d.input.cursor_icon());
            }
            let mut wait = d.input.wait();
            let mut wake_by = |time: Instant| {
                wait = match wait {
                    ControlFlow::WaitUntil(deadline) => ControlFlow::WaitUntil(deadline.min(time)),
                    ControlFlow::Wait => ControlFlow::WaitUntil(time),
                    ControlFlow::Poll => ControlFlow::Poll,
                };
            };
            if d.input.live.is_none() && d.input.firmware.running.is_none() {
                wake_by(d.input.next_device_poll);
            }
            #[cfg(target_os = "macos")]
            if let Some(deadline) = d.resize.settle(&d.window, now) {
                wake_by(deadline);
            }
            el.set_control_flow(wait);
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(d) = &mut self.desktop else { return };
        if matches!(event, WindowEvent::Resized(_)) {
            #[cfg(target_os = "macos")]
            d.resize.changed(Instant::now());
            // A new viewport can present the same pixels until a control changes.
            d.window.request_redraw();
        }
        let now = Instant::now();
        let device_changed = d.input.poll_device(now, live::device_available);
        let response = d.input.window_event(
            event,
            now,
            || Desktop::size(&d.window),
            || d.window.scale_factor(),
        );
        if response.open_live {
            #[cfg(target_arch = "wasm32")]
            let transport = live::connect_web();
            #[cfg(not(target_arch = "wasm32"))]
            let transport = live::Live::new();
            d.input.enter_live(Box::new(transport), now);
        }
        if response.redraw || device_changed {
            d.redraw();
        }
        if device_changed || response.open_live {
            d.window.set_cursor(d.input.cursor_icon());
        } else if let Some(cursor) = response.cursor {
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

#[cfg(target_arch = "wasm32")]
fn main() {
    use winit::platform::web::EventLoopExtWebSys;

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("browser event loop");
    web_shell::install(event_loop.create_proxy());
    event_loop.spawn_app(App { desktop: None });
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    let folder = if args.peek().is_some_and(|a| a == "--music") {
        args.next();
        Some(PathBuf::from(args.next().ok_or("missing music folder")?))
    } else {
        None
    };
    let diagnostics = args.peek().is_some_and(|a| a == "--diagnostics");
    if diagnostics {
        args.next();
    }
    let mode = args.next();
    const LIVE_COMMANDS: &str = "--live-log | --live-loader | --live-health | --live-wake | --live-size | --live-dma | --live-muted-test | --live-muted-stop | --live-rail-once | --live-rail-status | --live-amp-once | --live-amp-status | --live-tone-once | --live-tone-status";
    if let Some(
        mode @ ("--live-log" | "--live-loader" | "--live-health" | "--live-wake" | "--live-size"
        | "--live-dma" | "--live-muted-test" | "--live-muted-stop" | "--live-rail-once"
        | "--live-rail-status" | "--live-amp-once" | "--live-amp-status"
        | "--live-tone-once" | "--live-tone-status"),
    ) = mode.as_deref().and_then(|mode| mode.to_str())
    {
        if folder.is_some() || args.peek().is_some() {
            return Err(format!("usage: echolab-sim {LIVE_COMMANDS}").into());
        }
        return match mode {
            "--live-health" => live::health(),
            "--live-wake" => live::wake(),
            "--live-size" => live::size(),
            "--live-dma" => live::dma_snapshot(),
            "--live-muted-test" => live::muted_check(false),
            "--live-muted-stop" => live::muted_check(true),
            "--live-rail-once" => live::hardware_test(live::HardwareTest::Rail, true),
            "--live-rail-status" => live::hardware_test(live::HardwareTest::Rail, false),
            "--live-amp-once" => live::hardware_test(live::HardwareTest::Amp, true),
            "--live-amp-status" => live::hardware_test(live::HardwareTest::Amp, false),
            "--live-tone-once" => live::hardware_test(live::HardwareTest::Tone, true),
            "--live-tone-status" => live::hardware_test(live::HardwareTest::Tone, false),
            _ => Ok(live::diagnostics(mode == "--live-loader")?),
        };
    }
    let start_live = mode.as_deref().is_some_and(|mode| mode == "--live");
    if start_live && (folder.is_some() || args.peek().is_some()) {
        return Err("usage: echolab-sim --live".into());
    }
    if mode.is_none() || start_live {
        return Ok(EventLoop::new()?.run_app(&mut App {
            desktop: None,
            folder,
            start_live,
            diagnostics,
            firmware_paths: Vec::new(),
            sd_paths: Vec::new(),
        })?);
    }
    let mode = mode.unwrap();
    if mode == "--firmware" {
        let (firmware_paths, sd_paths) = firmware_ui::local::cli_paths(args)?;
        return Ok(EventLoop::new()?.run_app(&mut App {
            desktop: None,
            folder,
            start_live: false,
            diagnostics,
            firmware_paths,
            sd_paths,
        })?);
    }
    if mode != "--snapshot" && mode != "--oled" {
        return Err(format!("usage: echolab-sim --live | {LIVE_COMMANDS} | echolab-sim --firmware PATH [PATH ...] [--sd PATH]... | echolab-sim [--music FOLDER] [--diagnostics] [--snapshot|--oled PATH.png [select|back|prev|next|export|play|rotate|hello|SIGNED_STEPS|wait=MS]...]").into());
    }
    let path = args.next().ok_or("missing output PNG path")?;
    let mut instrument = Instrument::<Silent>::default();
    if !diagnostics {
        instrument.standalone();
    }
    if let Some(folder) = folder {
        instrument.load_music(folder);
        instrument.settle_library();
    }
    let mut orientation = Orientation::default();
    let mut hello = false;
    for action in args {
        let event = match action.to_str().ok_or("invalid action")? {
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
        };
        instrument.input_at(event, Instant::now());
        instrument.export_pending();
        instrument.settle_library();
    }
    let frame = if hello {
        Framebuffer::hello()
    } else {
        instrument.frame()
    };
    let image = if mode == "--snapshot" {
        let panel = Panel::new(2, orientation);
        let image = panel.draw(
            &frame,
            instrument.state(),
            instrument.steps,
            None,
            instrument.ui.music_selected(),
        );
        panel.draw_target(image, Target::default())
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

#[cfg(test)]
mod live_mode_tests {
    use super::*;
    use std::cell::RefCell;
    use winit::dpi::PhysicalPosition;
    use winit::event::DeviceId;
    use winit::keyboard::KeyCode::*;

    #[derive(Default)]
    struct Device {
        connected: bool,
        frame: Option<Framebuffer>,
        inputs: Vec<Event>,
        loader_requests: usize,
        accept_loader: bool,
    }

    impl LiveTransport for Rc<RefCell<Device>> {
        fn send(&mut self, event: Event) {
            self.borrow_mut().inputs.push(event);
        }
        fn request_loader(&mut self) -> bool {
            let mut device = self.borrow_mut();
            device.loader_requests += 1;
            device.accept_loader
        }
        fn poll(&mut self) -> Option<Framebuffer> {
            self.borrow_mut().frame.take()
        }
        fn status(&self) -> &str {
            if self.connected() {
                "Connected"
            } else {
                "Disconnected"
            }
        }
        fn connected(&self) -> bool {
            self.borrow().connected
        }
    }

    fn key(input: &mut DesktopInput<Silent>, now: Instant, key: KeyCode, state: ElementState) {
        input.key(
            PhysicalKey::Code(key),
            state,
            false,
            false,
            now,
            &mut WindowResponse::default(),
        );
    }

    fn route(input: &mut DesktopInput<Silent>, now: Instant, event: WindowEvent) -> WindowResponse {
        input.window_event(event, now, || PhysicalSize::new(WIDTH, HEIGHT), || 1.)
    }

    #[test]
    fn cli_firmware_paths_boot_and_cycle_without_accessing_live() {
        let folder = std::env::temp_dir().join(format!("echolab-nano-ui-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = folder.join("menu");
        let second = folder.join("other.bin");
        let mut rx = vec![0; 0x404];
        for (index, word) in rx[..0x400].chunks_exact_mut(4).enumerate() {
            let value: u32 = match index {
                0 => 0x0300_4000,
                7 | 8 | 9 | 10 | 13 => 0,
                _ => 0x0305_0401,
            };
            word.copy_from_slice(&value.to_le_bytes());
        }
        // Two valid Thumb programs that stay inside the firmware segment.
        rx[0x400..].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
        std::fs::write(&first, &rx).unwrap();
        rx[0x400..].copy_from_slice(&[0x01, 0x20, 0xfe, 0xe7]);
        std::fs::write(&second, &rx).unwrap();
        let (images, sd) =
            firmware_ui::local::cli_paths([first.into_os_string(), second.into_os_string()])
                .unwrap();
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        input.start_firmware(&images, &sd, now);
        std::fs::remove_dir_all(folder).unwrap();
        assert!(input.firmware.status().unwrap().contains("2 of 2"));
        assert!(!input.poll_device(now, || panic!("guest must not poll USB")));
        input.tick(now);
        assert!(
            input
                .firmware
                .running
                .as_ref()
                .unwrap()
                .deadline()
                .is_some()
        );
        key(&mut input, now, KeyCode::F6, ElementState::Pressed);
        assert!(input.firmware.status().unwrap().contains("1 of 2"));
        key(&mut input, now, KeyCode::ArrowRight, ElementState::Pressed);
        assert_eq!(input.firmware.running.as_ref().unwrap().steps, 1);
        assert_eq!(input.instrument.steps, 0);
        key(&mut input, now, KeyCode::F7, ElementState::Pressed);
        assert!(input.firmware.running.is_none());
        key(&mut input, now, KeyCode::F6, ElementState::Pressed);
        assert!(input.firmware.status().unwrap().contains("1 of 2"));
    }

    const SELECTOR: (f64, f64) = (130., 39.);
    const SIMULATOR: (f64, f64) = (130., 84.);
    const NANO: (f64, f64) = (130., 124.);
    const BOOT: (f64, f64) = (998., 32.);
    const CONFIRM: (f64, f64) = (848., 32.);

    fn move_mouse(input: &mut DesktopInput<Silent>, now: Instant, (x, y): (f64, f64)) {
        route(
            input,
            now,
            WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(x, y),
            },
        );
    }

    fn mouse(
        input: &mut DesktopInput<Silent>,
        now: Instant,
        state: ElementState,
    ) -> WindowResponse {
        route(
            input,
            now,
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                button: MouseButton::Left,
                state,
            },
        )
    }

    fn click(input: &mut DesktopInput<Silent>, now: Instant, point: (f64, f64)) -> WindowResponse {
        move_mouse(input, now, point);
        mouse(input, now, ElementState::Pressed);
        mouse(input, now, ElementState::Released)
    }

    #[test]
    fn usb_presence_only_enables_explicit_nano_selection() {
        use ElementState::{Pressed, Released};
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        assert_eq!(input.target(), Target::default());
        assert!(!input.poll_device(now, || false));
        click(&mut input, now, SELECTOR);
        assert!(input.target().open);
        move_mouse(&mut input, now, NANO);
        assert_eq!(input.cursor_icon(), CursorIcon::Default);
        assert!(!click(&mut input, now, NANO).open_live);
        assert!(input.live.is_none());

        let plugged = now + DEVICE_POLL_INTERVAL;
        assert!(
            !input.poll_device(plugged - Duration::from_millis(1), || panic!(
                "polled too soon"
            ))
        );
        assert!(input.poll_device(plugged, || true));
        assert!(input.target().available);
        assert!(!click(&mut input, plugged, NANO).open_live);
        assert!(input.live.is_none());

        click(&mut input, plugged, SELECTOR);
        move_mouse(&mut input, plugged, NANO);
        assert!(!mouse(&mut input, plugged, Pressed).open_live);
        move_mouse(&mut input, plugged, SIMULATOR);
        assert!(!mouse(&mut input, plugged, Released).open_live);
        assert!(input.target().open);

        move_mouse(&mut input, plugged, NANO);
        mouse(&mut input, plugged, Pressed);
        let unplugged = plugged + DEVICE_POLL_INTERVAL;
        assert!(input.poll_device(unplugged, || false));
        assert!(!mouse(&mut input, unplugged, Released).open_live);
        assert!(input.live.is_none());

        let restored = unplugged + DEVICE_POLL_INTERVAL;
        assert!(input.poll_device(restored, || true));
        assert!(click(&mut input, restored, NANO).open_live);
        assert!(!input.target().open);

        let device = Rc::new(RefCell::new(Device::default()));
        input.enter_live(Box::new(device.clone()), restored);
        assert!(input.target().live);
        assert!(!input.target().available);
        assert!(
            !input.poll_device(restored + DEVICE_POLL_INTERVAL, || panic!(
                "active live session"
            ))
        );
        device.borrow_mut().connected = true;
        let connected = restored + LIVE_POLL_INTERVAL;
        assert!(input.tick(connected));
        assert!(input.target().available);
        device.borrow_mut().connected = false;
        let disconnected = connected + LIVE_POLL_INTERVAL;
        assert!(input.tick(disconnected));
        assert!(input.target().live);
        assert!(!input.target().available);
        click(&mut input, disconnected, SELECTOR);
        click(&mut input, disconnected, SIMULATOR);
        assert!(!input.target().live);
    }

    #[test]
    fn target_menu_dismissal_consumes_input_without_activating_controls() {
        use ElementState::{Pressed, Released};
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        click(&mut input, now, SELECTOR);
        key(&mut input, now, ArrowRight, Pressed);
        click(&mut input, now, (293., 111.));
        assert!(!input.target().open);
        assert_eq!(input.instrument.steps, 0);
        assert_eq!(input.instrument.state(), State::Stopped);

        for dismiss in [Escape, KeyB, KeyL, KeyW] {
            click(&mut input, now, SELECTOR);
            key(&mut input, now, dismiss, Pressed);
            key(&mut input, now, dismiss, Released);
            assert_eq!(input.target().open, dismiss != Escape);
            route(&mut input, now, WindowEvent::Focused(false));
            assert!(!input.target().open);
        }
    }

    #[test]
    fn loader_requires_a_separate_confirmation_click_and_queues_once() {
        use ElementState::{Pressed, Released};
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        move_mouse(&mut input, now, BOOT);
        assert_eq!(input.hovered(), None);
        let device = Rc::new(RefCell::new(Device {
            connected: true,
            accept_loader: true,
            ..Device::default()
        }));
        input.enter_live(Box::new(device.clone()), now);
        assert_eq!(input.cursor_icon(), CursorIcon::Pointer);
        mouse(&mut input, now, Pressed);
        move_mouse(&mut input, now, CONFIRM);
        mouse(&mut input, now, Released);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        click(&mut input, now, BOOT);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Confirming);
        mouse(&mut input, now, Released);
        assert_eq!(device.borrow().loader_requests, 0);
        click(&mut input, now, BOOT);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        click(&mut input, now, BOOT);
        click(&mut input, now, CONFIRM);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Requested);
        assert_eq!(input.cursor_icon(), CursorIcon::Default);
        for point in [CONFIRM, BOOT, CONFIRM] {
            click(&mut input, now, point);
        }
        assert_eq!(device.borrow().loader_requests, 1);
        assert!(device.borrow().inputs.is_empty());
    }

    #[test]
    fn loader_confirmation_cancels_on_escape_focus_loss_and_disconnect() {
        use ElementState::{Pressed, Released};
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        let device = Rc::new(RefCell::new(Device {
            connected: true,
            accept_loader: true,
            ..Device::default()
        }));
        input.enter_live(Box::new(device.clone()), now);
        click(&mut input, now, BOOT);
        key(&mut input, now, Escape, Pressed);
        click(&mut input, now, CONFIRM);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        click(&mut input, now, BOOT);
        route(&mut input, now, WindowEvent::Focused(false));
        click(&mut input, now, CONFIRM);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        click(&mut input, now, BOOT);
        move_mouse(&mut input, now, CONFIRM);
        mouse(&mut input, now, Pressed);
        device.borrow_mut().connected = false;
        mouse(&mut input, now, Released); // Before the next scheduled poll.
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        assert!(input.tick(now + LIVE_POLL_INTERVAL));
        click(&mut input, now + LIVE_POLL_INTERVAL, BOOT);
        assert_eq!(input.cursor_icon(), CursorIcon::Default);
        device.borrow_mut().connected = true;
        let reconnected = now + 2 * LIVE_POLL_INTERVAL;
        assert!(input.tick(reconnected));
        click(&mut input, reconnected, CONFIRM);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        click(&mut input, reconnected, BOOT);
        move_mouse(&mut input, reconnected, CONFIRM);
        mouse(&mut input, reconnected, Pressed);
        device.borrow_mut().connected = false;
        assert!(input.tick(reconnected + LIVE_POLL_INTERVAL));
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Ready);
        assert!(input.pressed.is_none());
        device.borrow_mut().connected = true;
        let reconnected = reconnected + 2 * LIVE_POLL_INTERVAL;
        assert!(input.tick(reconnected));
        mouse(&mut input, reconnected, Released);
        assert_eq!(device.borrow().loader_requests, 0);
        assert!(device.borrow().inputs.is_empty());
    }

    #[test]
    fn rejected_loader_request_requires_fresh_confirmation() {
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        let device = Rc::new(RefCell::new(Device {
            connected: true,
            ..Device::default()
        }));
        input.enter_live(Box::new(device.clone()), now);
        click(&mut input, now, BOOT);
        click(&mut input, now, CONFIRM);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::QueueFailed);
        click(&mut input, now, CONFIRM);
        click(&mut input, now, BOOT);
        assert_eq!(device.borrow().loader_requests, 1);
        device.borrow_mut().accept_loader = true;
        click(&mut input, now, CONFIRM);
        assert_eq!(input.live.as_ref().unwrap().loader, Loader::Requested);
        assert_eq!(device.borrow().loader_requests, 2);
    }

    #[test]
    fn live_keyboard_mouse_and_hold_route_to_the_device() {
        use ElementState::{Pressed, Released};
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        let local_frame = input.instrument.frame();
        let device = Rc::new(RefCell::new(Device {
            connected: true,
            frame: Some(Framebuffer::hello()),
            ..Device::default()
        }));
        input.enter_live(Box::new(device.clone()), now);
        assert!(input.tick(now));
        assert_eq!(input.live.as_ref().unwrap().frame, Framebuffer::hello());
        assert_eq!(
            input.wait(),
            ControlFlow::WaitUntil(now + LIVE_POLL_INTERVAL)
        );

        key(&mut input, now, ArrowRight, Pressed);
        for button in [Enter, Space, BracketLeft, BracketRight, KeyW] {
            key(&mut input, now, button, Pressed);
            key(&mut input, now, button, Released);
        }
        let device_id = DeviceId::dummy();
        route(
            &mut input,
            now,
            WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(113., 258.),
            },
        );
        route(
            &mut input,
            now,
            WindowEvent::MouseWheel {
                device_id,
                delta: MouseScrollDelta::LineDelta(0., 2.),
                phase: TouchPhase::Moved,
            },
        );
        route(
            &mut input,
            now,
            WindowEvent::MouseInput {
                device_id,
                state: Pressed,
                button: MouseButton::Left,
            },
        );
        assert!(input.tick(now + input::HOLD));
        route(
            &mut input,
            now + input::HOLD,
            WindowEvent::MouseInput {
                device_id,
                state: Released,
                button: MouseButton::Left,
            },
        );
        route(
            &mut input,
            now + input::HOLD,
            WindowEvent::DroppedFile(PathBuf::from("music")),
        );
        route(&mut input, now + input::HOLD, WindowEvent::Focused(false));

        assert_eq!(
            device.borrow().inputs,
            [
                Event::Rotate(1),
                Event::Select,
                Event::Play,
                Event::Previous,
                Event::Next,
                Event::Rotate(-2),
                Event::Back,
            ]
        );
        assert_eq!(input.instrument.frame(), local_frame);
        assert_eq!(input.instrument.steps, 0);
        assert_eq!(input.instrument.state(), State::Stopped);
        assert_eq!(input.last_tick, now);

        key(&mut input, now + input::HOLD, KeyL, Pressed);
        assert!(input.live.is_some());
        click(&mut input, now + input::HOLD, SELECTOR);
        click(&mut input, now + input::HOLD, SIMULATOR);
        assert!(input.live.is_none());
        assert_eq!(input.last_tick, now + input::HOLD);
        key(&mut input, now + input::HOLD, ArrowRight, Pressed);
        assert_eq!(input.instrument.steps, 1);
        assert_eq!(device.borrow().inputs.len(), 7);
    }

    #[test]
    fn disconnect_clears_the_mirror_and_cancels_pending_input() {
        let now = Instant::now();
        let mut input = DesktopInput::<Silent>::new(now);
        let device = Rc::new(RefCell::new(Device {
            connected: true,
            frame: Some(Framebuffer::hello()),
            ..Device::default()
        }));
        input.enter_live(Box::new(device.clone()), now);
        assert!(input.tick(now));
        key(&mut input, now, Enter, ElementState::Pressed);
        device.borrow_mut().connected = false;
        assert!(input.tick(now + LIVE_POLL_INTERVAL));
        let live = input.live.as_ref().unwrap();
        assert_eq!(live.frame, Framebuffer::default());
        assert_eq!(live.status, "Disconnected");
        assert!(input.pressed.is_none());
        key(&mut input, now, ArrowRight, ElementState::Pressed);

        device.borrow_mut().connected = true;
        assert!(input.tick(now + 2 * LIVE_POLL_INTERVAL));
        key(&mut input, now, Enter, ElementState::Released);
        assert!(device.borrow().inputs.is_empty());
        device.borrow_mut().frame = Some(Framebuffer::hello());
        assert!(input.tick(now + 3 * LIVE_POLL_INTERVAL));
        assert_eq!(input.live.as_ref().unwrap().frame, Framebuffer::hello());
    }
}
