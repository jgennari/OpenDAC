#![deny(unsafe_code)]
mod chassis_preference;
mod device;
mod firmware_ui;
mod input;
#[cfg(target_os = "macos")]
mod macos_window;
mod nano_sound;
mod panel;
mod viewport;
#[cfg(target_arch = "wasm32")]
mod web_shell;
use viewport::Viewport;

use firmware_ui::Firmware;
use input::{Press, Source};
use opendac::ui::{Event, Framebuffer};
use panel::{Control, Loader, Orientation, Panel, Target, TargetHit, target_hit};
#[cfg(not(target_arch = "wasm32"))]
use panel::{HEIGHT, WIDTH};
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
const DEVICE_FRAME_POLL_INTERVAL: Duration = Duration::from_millis(32);

trait DeviceTransport {
    fn send(&mut self, event: Event);
    fn request_loader(&mut self) -> bool;
    fn poll(&mut self) -> Option<Framebuffer>;
    fn status(&self) -> device::Status;
    fn connected(&self) -> bool;
}

impl DeviceTransport for device::Device {
    fn send(&mut self, event: Event) {
        self.send(event);
    }
    fn request_loader(&mut self) -> bool {
        device::Device::request_loader(self)
    }
    fn poll(&mut self) -> Option<Framebuffer> {
        self.poll()
    }
    fn status(&self) -> device::Status {
        self.status()
    }
    fn connected(&self) -> bool {
        self.connected()
    }
}

struct DeviceSession {
    transport: Box<dyn DeviceTransport>,
    frame: Framebuffer,
    status: device::Status,
    connected: bool,
    loader: Loader,
    next_poll: Instant,
    steps: i32,
}

impl DeviceSession {
    fn new(transport: Box<dyn DeviceTransport>, now: Instant) -> Self {
        Self {
            status: transport.status(),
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
        self.next_poll = now + DEVICE_FRAME_POLL_INTERVAL;
        let frame = self.transport.poll();
        let connected = self.transport.connected();
        let mut changed = self.connected != connected;
        self.connected = connected;
        let status = self.transport.status();
        if self.status != status {
            self.status = status;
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
    input: DesktopInput,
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
            let image = if let Some(device) = &self.input.device {
                self.panel.draw_nano(
                    &device.frame,
                    device.steps,
                    pressed,
                    device.connected,
                    device.loader,
                )
            } else if let Some(guest) = &self.input.firmware.running {
                self.panel.draw_nano(
                    &self.input.orientation.guest_frame(&guest.frame),
                    guest.steps,
                    pressed,
                    false,
                    Loader::Ready,
                )
            } else {
                self.panel.draw_empty(self.input.firmware.error())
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
        #[cfg(not(target_arch = "wasm32"))]
        {
            let status = self.input.firmware.status();
            let title = status.map_or_else(
                || "OpenDAC".to_owned(),
                |status| format!("OpenDAC — {status}"),
            );
            if self.window.title() != title {
                self.window.set_title(&title);
            }
        }
        #[cfg(target_arch = "wasm32")]
        web_shell::show_status(
            self.input
                .device
                .as_ref()
                .map(|device| match device.status {
                    device::Status::Message(message) => message,
                    device::Status::Connected(flags) => device::device_status(flags),
                }),
            self.input.firmware.error(),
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
    open_device: bool,
    #[cfg(not(target_arch = "wasm32"))]
    open_firmware: bool,
}

struct DesktopInput {
    loader_held: bool,
    orientation: Orientation,
    cursor: (f32, f32),
    pressed: Option<Press>,
    scroll: f32,
    #[cfg(target_arch = "wasm32")]
    last_turn: Option<(Instant, i32)>,
    modified: bool,
    device: Option<DeviceSession>,
    firmware: Firmware,
    device_available: bool,
    next_device_poll: Instant,
    target_open: bool,
    target_pressed: Option<TargetHit>,
    #[cfg(target_arch = "wasm32")]
    touch_id: Option<u64>,
}

impl DesktopInput {
    fn new(now: Instant) -> Self {
        Self {
            orientation: Orientation::default(),
            cursor: (0., 0.),
            pressed: None,
            scroll: 0.,
            #[cfg(target_arch = "wasm32")]
            last_turn: None,
            modified: false,
            device: None,
            firmware: Firmware::default(),
            device_available: false,
            next_device_poll: now,
            target_open: false,
            target_pressed: None,
            #[cfg(target_arch = "wasm32")]
            touch_id: None,
            loader_held: false,
        }
    }
    fn enter_device(&mut self, transport: Box<dyn DeviceTransport>, now: Instant) {
        self.firmware.leave();
        self.device = Some(DeviceSession::new(transport, now));
        self.target_open = false;
        self.cancel_gesture();
    }
    fn firmware_selected(&mut self) {
        self.device = None;
        self.restore_orientation();
        self.target_open = false;
        self.cancel_gesture();
    }
    fn restore_orientation(&mut self) {
        self.orientation = self
            .firmware
            .active_key()
            .map(chassis_preference::load)
            .unwrap_or_default();
    }
    fn enter_emulator(&mut self, now: Instant) {
        self.device = None;
        self.firmware.resume(now);
        self.restore_orientation();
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
                "{}: {}",
                path.display(),
                firmware_ui::local::IMAGE_TYPES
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
            device_selected: self.device.is_some(),
            available: self
                .device
                .as_ref()
                .map_or(self.device_available, |device| device.connected),
            open: self.target_open,
            status: self.device.as_ref().and_then(|device| {
                (device.loader != Loader::Confirming && !cfg!(target_arch = "wasm32"))
                    .then_some(device.status)
            }),
        }
    }

    fn poll_device(&mut self, now: Instant, available: impl FnOnce() -> bool) -> bool {
        if self.device.is_some() || now < self.next_device_poll {
            return false;
        }
        self.next_device_poll = now + DEVICE_POLL_INTERVAL;
        let previous = std::mem::replace(&mut self.device_available, available());
        if !self.device_available && self.target_pressed == Some(TargetHit::Device) {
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
                        TargetHit::Emulator if self.device.is_some() => self.enter_emulator(now),
                        #[cfg(not(target_arch = "wasm32"))]
                        TargetHit::OpenFirmware => response.open_firmware = true,
                        TargetHit::Device if self.device_available && self.device.is_none() => {
                            response.open_device = true;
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
        let wheel = self
            .pressed
            .take()
            .is_some_and(|p| p.control == Control::Wheel);
        if (wheel || self.loader_held)
            && self.device.is_none()
            && let Some(guest) = &mut self.firmware.running
        {
            guest.gesture(firmware_ui::VirtualInput::Cancel);
        }
        self.loader_held = false;
        self.target_pressed = None;
        #[cfg(target_arch = "wasm32")]
        {
            self.touch_id = None;
            self.last_turn = None;
        }
        self.scroll = 0.;
    }
    fn cancel_loader(&mut self) -> bool {
        if let Some(device) = &mut self.device
            && device.loader == Loader::Confirming
        {
            device.loader = Loader::Ready;
            self.cancel_gesture();
            return true;
        }
        false
    }
    fn controls_available(&self) -> bool {
        self.device.as_ref().is_some_and(|device| device.connected)
            || self
                .firmware
                .running
                .as_ref()
                .is_some_and(|guest| guest.deadline().is_some())
    }
    fn dispatch(&mut self, event: Event) {
        if let Some(device) = &mut self.device {
            if !device.connected || event == Event::Export {
                return;
            }
            if let Event::Rotate(steps) = event {
                if let Some(press) = &mut self.pressed {
                    press.turned();
                }
                device.steps = device.steps.wrapping_add(steps);
            }
            device.transport.send(event);
        } else if let Some(guest) = &mut self.firmware.running {
            guest.input(self.orientation.guest_input(event));
        }
    }
    fn hovered(&self) -> Option<Control> {
        if self.target_open || target_hit(self.cursor, self.target()).is_some() {
            return None;
        }
        if !cfg!(target_arch = "wasm32")
            && let Some(device) = &self.device
            && device.connected
            && let Some(control) = device.loader.hit(self.cursor)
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
            ElementState::Pressed if self.pressed.is_none() && !self.loader_held => {
                self.pressed = key
                    .filter(|_| self.controls_available())
                    .map(|control| Press::new(control, source, self.cursor, now));
                if self.device.is_none()
                    && self
                        .pressed
                        .as_ref()
                        .is_some_and(|p| p.control == Control::Wheel)
                {
                    self.dispatch(Event::WheelPress);
                }
            }
            ElementState::Released if self.pressed.as_ref().is_some_and(|p| p.source == source) => {
                let p = self.pressed.take().unwrap();
                if source == Source::Mouse && p.control != Control::Wheel && key != Some(p.control)
                {
                    return true;
                }
                if matches!(p.control, Control::BootLoader | Control::CancelLoader) {
                    if let Some(device) = &mut self.device {
                        device.loader_click(p.control);
                    }
                } else if self.device.is_none() && p.control == Control::Wheel {
                    self.dispatch(Event::WheelRelease);
                } else if let Some(event) = p.release(now) {
                    self.dispatch(event);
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
                input::FirmwareKey::Open => response.open_firmware = true,
                input::FirmwareKey::Next if self.firmware.next(now) => self.firmware_selected(),
                input::FirmwareKey::Next => {}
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
        if key == KeyL
            && self.device.is_none()
            && !repeat
            && down != self.loader_held
            && (!down || (!self.modified && self.pressed.is_none()))
            && let Some(guest) = &mut self.firmware.running
        {
            self.loader_held = down;
            guest.gesture(firmware_ui::VirtualInput::Loader(down));
            return;
        }
        let event = match key {
            KeyR if down && !repeat && !self.modified => {
                self.orientation.toggle();
                if let Some(key) = self.firmware.active_key() {
                    chassis_preference::save(key, self.orientation);
                }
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
        self.dispatch(event);
        response.redraw = true;
    }
    fn tick(&mut self, now: Instant) -> bool {
        let mut redraw = if let Some(device) = &mut self.device {
            let was_connected = device.connected;
            let changed = device.poll(now);
            if was_connected != device.connected {
                self.cancel_gesture();
            }
            changed
        } else {
            self.firmware.tick(now)
        };
        if self.device.is_some()
            && let Some(event) = self.pressed.as_mut().and_then(|p| p.hold(now))
        {
            self.dispatch(event);
            redraw = true;
        }
        redraw
    }
    fn wait(&self) -> ControlFlow {
        let button = self.pressed.as_ref().and_then(Press::deadline);
        if let Some(device) = &self.device {
            let deadline = button.into_iter().fold(device.next_poll, Instant::min);
            return ControlFlow::WaitUntil(deadline);
        }
        if let Some(guest) = &self.firmware.running {
            return guest
                .deadline()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        }
        ControlFlow::Wait
    }
    fn pointer_moved(
        &mut self,
        position: winit::dpi::PhysicalPosition<f64>,
        size: PhysicalSize<u32>,
        response: &mut WindowResponse,
    ) {
        self.cursor = Viewport::new(size.width, size.height).logical(position.x, position.y);
        response.cursor = Some(self.cursor_icon());
        if let Some(event) = self
            .pressed
            .as_mut()
            .and_then(|press| press.drag(self.cursor))
        {
            self.dispatch(event);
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
        if response.redraw && self.device.is_some() {
            response.cursor = Some(self.cursor_icon());
        }
        match event {
            WindowEvent::CloseRequested => {
                self.firmware.leave();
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
                    || (self.device.is_none() && path.is_dir()) =>
            {
                let append = !path.is_dir();
                self.load_firmware_media(&[path], append, now);
                response.redraw = true;
            }
            WindowEvent::RedrawRequested => response.draw = true,
            WindowEvent::Focused(false) => {
                if let Some(guest) = &mut self.firmware.running {
                    guest.mute();
                }
                self.cancel_gesture();
                self.cancel_loader();
                self.target_open = false;
                self.modified = false;
                response.redraw = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer_moved(position, window_size(), &mut response);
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
                            self.pointer_moved(touch.location, window_size(), &mut response);
                            self.pointer_button(ElementState::Pressed, now, &mut response);
                        }
                        TouchPhase::Moved => {
                            self.pointer_moved(touch.location, window_size(), &mut response);
                        }
                        TouchPhase::Ended => {
                            self.touch_id = None;
                            self.pointer_moved(touch.location, window_size(), &mut response);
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
                #[cfg(target_arch = "wasm32")]
                let steps = if self.device.is_none() {
                    // A trackpad gesture sends many small deltas. Respond on its
                    // first event and pace repeats without queuing momentum.
                    let direction = steps.signum() as i32;
                    if steps == 0.
                        || self.last_turn.is_some_and(|(last, sign)| {
                            sign == direction
                                && now.duration_since(last) < Duration::from_millis(75)
                        })
                    {
                        return response;
                    }
                    self.last_turn = Some((now, direction));
                    direction as f32
                } else {
                    steps
                };
                if let Some(e) = input::accumulate(&mut self.scroll, steps) {
                    self.dispatch(e);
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
    start_device: bool,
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
        let d = self.desktop.get_or_insert_with(|| Desktop::new(el));
        #[cfg(not(target_arch = "wasm32"))]
        if std::mem::take(&mut self.start_device) {
            d.input
                .enter_device(Box::new(device::Device::new()), Instant::now());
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
        }
        d.window.set_cursor(d.input.cursor_icon());
        d.redraw();
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(d) = &mut self.desktop {
            d.input.device = None;
            d.input.firmware.leave();
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(d) = &mut self.desktop {
            let now = Instant::now();
            let device_changed = d.input.poll_device(now, device::device_available);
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
            if d.input.device.is_none() {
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
        let device_changed = d.input.poll_device(now, device::device_available);
        let response = d.input.window_event(
            event,
            now,
            || Desktop::size(&d.window),
            || d.window.scale_factor(),
        );
        #[cfg(not(target_arch = "wasm32"))]
        if response.open_firmware
            && let Some(path) = firmware_ui::local::pick_image(&d.window)
        {
            d.input.load_firmware_path(&path, Instant::now());
        }
        if response.open_device {
            #[cfg(target_arch = "wasm32")]
            let transport = device::connect_web();
            #[cfg(not(target_arch = "wasm32"))]
            let transport = device::Device::new();
            d.input.enter_device(Box::new(transport), now);
        }
        if response.redraw || device_changed {
            d.redraw();
        }
        if device_changed || response.open_device {
            d.window.set_cursor(d.input.cursor_icon());
        } else if let Some(cursor) = response.cursor {
            d.window.set_cursor(cursor);
        }
        #[cfg(target_arch = "wasm32")]
        if response.cursor.is_some() || device_changed || response.open_device {
            web_shell::wheel_hover(&d.window, d.input.hovered() == Some(Control::Wheel));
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

    // The Nano worker initializes these bindings without starting winit.
    if web_sys::window().is_none() {
        return;
    }
    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("browser event loop");
    web_shell::install(event_loop.create_proxy());
    event_loop.spawn_app(App { desktop: None });
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1).peekable();
    let mode = args.next();
    const DEVICE_COMMANDS: &str = "--device-log | --device-loader | --device-health | --device-size | --device-dma | --device-dac [--presence] | --device-qualify SECONDS";
    if mode.as_deref().and_then(|mode| mode.to_str()) == Some("--device-qualify") {
        let duration = qualify_duration(args.next().as_deref(), args.next().is_some())?;
        return device::qualify(duration);
    }
    if mode.as_deref().and_then(|mode| mode.to_str()) == Some("--device-dac") {
        let presence_only = match args.next() {
            None => false,
            Some(arg) if arg == "--presence" && args.peek().is_none() => true,
            _ => return Err("usage: opendac-sim --device-dac [--presence]".into()),
        };
        return device::dac_snapshot(presence_only);
    }
    if let Some(
        mode @ ("--device-log" | "--device-loader" | "--device-health" | "--device-size"
        | "--device-dma"),
    ) = mode.as_deref().and_then(|mode| mode.to_str())
    {
        if args.peek().is_some() {
            return Err(format!("usage: opendac-sim {DEVICE_COMMANDS}").into());
        }
        return match mode {
            "--device-health" => device::health(),
            "--device-size" => device::size(),
            "--device-dma" => device::dma_snapshot(),
            _ => Ok(device::diagnostics(mode == "--device-loader")?),
        };
    }
    let usage = format!(
        "usage: opendac-sim [--device | {DEVICE_COMMANDS} | --firmware PATH [PATH ...] [--sd PATH]... | --snapshot|--oled FIRMWARE PATH.png [select|back|prev|next|play|rotate|SIGNED_STEPS]...]"
    );
    let (start_device, firmware_paths, sd_paths) = match mode.as_ref().and_then(|arg| arg.to_str())
    {
        None if mode.is_none() => (false, vec![], vec![]),
        Some("--device") if args.peek().is_none() => (true, vec![], vec![]),
        Some("--firmware") => {
            let (images, media) = firmware_ui::local::cli_paths(args)?;
            (false, images, media)
        }
        Some("--help") => {
            println!("{usage}");
            return Ok(());
        }
        Some(kind @ ("--snapshot" | "--oled")) => return snapshot(kind, args),
        _ => return Err(usage.into()),
    };
    EventLoop::new()?.run_app(&mut App {
        desktop: None,
        start_device,
        firmware_paths,
        sd_paths,
    })?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn qualify_duration(
    seconds: Option<&std::ffi::OsStr>,
    has_extra: bool,
) -> Result<std::time::Duration, &'static str> {
    let seconds = seconds
        .and_then(|value| value.to_str())
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|seconds| !has_extra && (1..=3600).contains(seconds))
        .ok_or("usage: opendac-sim --device-qualify SECONDS (1..3600)")?;
    Ok(std::time::Duration::from_secs(seconds))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn qualify_duration_requires_one_decimal_argument_in_range() {
    use std::ffi::OsStr;

    for seconds in [1, 3600] {
        assert_eq!(
            qualify_duration(Some(OsStr::new(&seconds.to_string())), false),
            Ok(std::time::Duration::from_secs(seconds))
        );
    }
    for invalid in [
        "",
        "0",
        "3601",
        "+1",
        "-1",
        "1.5",
        "abc",
        "99999999999999999999",
    ] {
        assert!(qualify_duration(Some(OsStr::new(invalid)), false).is_err());
    }
    assert!(qualify_duration(None, false).is_err());
    assert!(qualify_duration(Some(OsStr::new("1")), true).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
fn snapshot(
    mode: &str,
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<(), Box<dyn std::error::Error>> {
    let image = args.next().ok_or("missing firmware path")?;
    let path = args.next().ok_or("missing output PNG path")?;
    let mut nano = opendac_sim::nano::Nano::load(&std::fs::read(image)?)?;
    let mut orientation = Orientation::default();
    let mut steps = 0i32;
    // Allow the same boot and debounce budgets as the linked-player test.
    nano.run(24_000_000)?;
    // V3 guests can still be loading overlays when the player is ready.
    if nano.frame().iter().all(|byte| *byte == 0) {
        nano.run(126_000_000)?;
    }
    nano.drain();
    for action in args {
        let event = match action.to_str().ok_or("invalid action")? {
            "play" => Event::Play,
            "rotate" => {
                orientation.toggle();
                continue;
            }
            "select" => Event::Select,
            "back" => Event::Back,
            "prev" => Event::Previous,
            "next" => Event::Next,
            n => Event::Rotate(n.parse()?),
        };
        if let Event::Rotate(n) = event {
            steps = steps.wrapping_add(n);
        }
        nano.input(orientation.guest_input(event));
        nano.run(5_000_000)?;
        nano.drain();
    }
    let frame = orientation.guest_frame(&opendac::device_protocol::framebuffer(nano.frame()));
    let image = if mode == "--snapshot" {
        let panel = Panel::new(2, orientation);
        let image = panel.draw_nano(&frame, steps, None, false, Loader::Ready);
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
