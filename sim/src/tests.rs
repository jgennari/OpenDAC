use super::*;
use std::cell::RefCell;
use winit::dpi::PhysicalPosition;
use winit::event::DeviceId;
use winit::keyboard::{KeyCode::*, ModifiersState};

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
    fn status(&self) -> live::Status {
        if self.connected() {
            live::Status::Connected(3)
        } else {
            live::Status::Message("Disconnected")
        }
    }
    fn connected(&self) -> bool {
        self.borrow().connected
    }
}

fn key(input: &mut DesktopInput, now: Instant, key: KeyCode, state: ElementState) {
    input.key(
        PhysicalKey::Code(key),
        state,
        false,
        false,
        now,
        &mut WindowResponse::default(),
    );
}

fn route(input: &mut DesktopInput, now: Instant, event: WindowEvent) -> WindowResponse {
    input.window_event(event, now, || PhysicalSize::new(WIDTH, HEIGHT), || 1.)
}

#[test]
fn cli_firmware_paths_boot_and_cycle_with_live_available() {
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
        firmware_ui::local::cli_paths([first.into_os_string(), second.into_os_string()]).unwrap();
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    input.start_firmware(&images, &sd, now);
    std::fs::remove_dir_all(folder).unwrap();
    assert!(input.firmware.status().unwrap().contains("2 of 2"));
    assert!(input.poll_device(now, || true));
    assert!(input.target().available);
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
    let device = Rc::new(RefCell::new(Device::default()));
    input.enter_live(Box::new(device), now);
    assert!(input.firmware.running.is_none());
    input.enter_emulator(now);
    assert!(input.firmware.status().unwrap().contains("1 of 2"));
}

const SELECTOR: (f64, f64) = (130., 39.);
const EMULATOR: (f64, f64) = (130., 84.);
const NANO: (f64, f64) = (130., 124.);
const BOOT: (f64, f64) = (998., 32.);
const CONFIRM: (f64, f64) = (848., 32.);

fn move_mouse(input: &mut DesktopInput, now: Instant, (x, y): (f64, f64)) {
    route(
        input,
        now,
        WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, y),
        },
    );
}

fn mouse(input: &mut DesktopInput, now: Instant, state: ElementState) -> WindowResponse {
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

fn click(input: &mut DesktopInput, now: Instant, point: (f64, f64)) -> WindowResponse {
    move_mouse(input, now, point);
    mouse(input, now, ElementState::Pressed);
    mouse(input, now, ElementState::Released)
}

#[test]
fn emulator_requires_a_binary_before_accepting_controls() {
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    assert!(!input.controls_available());
    key(&mut input, now, Enter, ElementState::Pressed);
    assert!(input.pressed.is_none());
    assert!(click(&mut input, now, BOOT).open_firmware);
    assert!(keyboard_event(&mut input, now, F5, ElementState::Pressed, false).open_firmware);
    assert!(!keyboard_event(&mut input, now, F5, ElementState::Pressed, true).open_firmware);
    assert!(input.firmware.running.is_none());
    input.load_firmware_path(std::path::Path::new("not-a-binary.txt"), now);
    assert!(input.firmware.error().is_some());
    assert!(!input.controls_available());
}

#[test]
fn usb_presence_only_enables_explicit_nano_selection() {
    use ElementState::{Pressed, Released};
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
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
    move_mouse(&mut input, plugged, EMULATOR);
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
    click(&mut input, disconnected, EMULATOR);
    assert!(!input.target().live);
}

#[test]
fn target_menu_dismissal_consumes_input_without_activating_controls() {
    use ElementState::{Pressed, Released};
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    click(&mut input, now, SELECTOR);
    key(&mut input, now, ArrowRight, Pressed);
    click(&mut input, now, (293., 111.));
    assert!(!input.target().open);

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
    let mut input = DesktopInput::new(now);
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
    let mut input = DesktopInput::new(now);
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
    let mut input = DesktopInput::new(now);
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
    let mut input = DesktopInput::new(now);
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

    key(&mut input, now + input::HOLD, KeyL, Pressed);
    assert!(input.live.is_some());
    click(&mut input, now + input::HOLD, SELECTOR);
    click(&mut input, now + input::HOLD, EMULATOR);
    assert!(input.live.is_none());
    key(&mut input, now + input::HOLD, ArrowRight, Pressed);
    assert_eq!(device.borrow().inputs.len(), 7);
}

#[test]
fn disconnect_clears_the_mirror_and_cancels_pending_input() {
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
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
    assert_eq!(live.status, live::Status::Message("Disconnected"));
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

fn connected_input(now: Instant) -> DesktopInput {
    let mut input = DesktopInput::new(now);
    input.enter_live(
        Box::new(Rc::new(RefCell::new(Device {
            connected: true,
            ..Device::default()
        }))),
        now,
    );
    input.tick(now);
    input
}
fn route_at_size(
    input: &mut DesktopInput,
    now: Instant,
    event: WindowEvent,
    size: PhysicalSize<u32>,
) -> WindowResponse {
    input.window_event(event, now, || size, || 2.)
}

// Winit's KeyEvent has a private platform payload. Exercise the same
// physical-key fields the window handler forwards to the router.
fn keyboard_event(
    input: &mut DesktopInput,
    now: Instant,
    key: KeyCode,
    state: ElementState,
    repeat: bool,
) -> WindowResponse {
    let mut response = WindowResponse {
        redraw: input.tick(now),
        ..WindowResponse::default()
    };
    input.key(
        PhysicalKey::Code(key),
        state,
        repeat,
        false,
        now,
        &mut response,
    );
    response
}

fn cursor(x: f64, y: f64) -> WindowEvent {
    WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, y),
    }
}

fn mouse_event(button: MouseButton, state: ElementState) -> WindowEvent {
    WindowEvent::MouseInput {
        device_id: DeviceId::dummy(),
        button,
        state,
    }
}

fn scroll(delta: MouseScrollDelta, phase: TouchPhase) -> WindowEvent {
    WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta,
        phase,
    }
}

#[test]
fn desktop_keyboard_respects_modifiers_and_repeat_policy() {
    use ElementState::*;
    use KeyCode::*;
    let now = Instant::now();
    let mut input = connected_input(now);
    route(
        &mut input,
        now,
        WindowEvent::ModifiersChanged(ModifiersState::SUPER.into()),
    );
    for shortcut in [KeyR, KeyW, Space] {
        assert!(!keyboard_event(&mut input, now, shortcut, Pressed, false).redraw);
        assert!(!keyboard_event(&mut input, now, shortcut, Released, false).redraw);
    }
    assert_eq!(input.orientation, Orientation::WheelLeft);
    for (state, repeat) in [(Pressed, false), (Pressed, true), (Released, false)] {
        keyboard_event(&mut input, now, ArrowRight, state, repeat);
    }
    assert_eq!(input.live.as_ref().unwrap().steps, 2);
    let mut response = WindowResponse::default();
    input.key(
        PhysicalKey::Code(ArrowRight),
        Pressed,
        false,
        true,
        now,
        &mut response,
    );
    assert!(!response.redraw);
    assert_eq!(input.live.as_ref().unwrap().steps, 2);
}

#[test]
fn desktop_mouse_hits_distinct_controls_in_both_orientations() {
    use ElementState::*;
    let now = Instant::now();
    let mut input = connected_input(now);
    for controls in [
        [(293., 111.), (416., 111.), (512., 111.), (113., 258.)],
        [(827., 405.), (608., 405.), (704., 405.), (1007., 258.)],
    ] {
        for ((x, y), expected) in controls.into_iter().zip([
            Control::Play,
            Control::Previous,
            Control::Next,
            Control::Wheel,
        ]) {
            let size = PhysicalSize::new(2 * WIDTH + 100, 2 * HEIGHT);
            let response = route_at_size(&mut input, now, cursor(50. + 2. * x, 2. * y), size);
            assert_eq!(
                response.cursor,
                Some(if expected == Control::Wheel {
                    CursorIcon::Grab
                } else {
                    CursorIcon::Pointer
                })
            );
            assert!(!route(&mut input, now, mouse_event(MouseButton::Right, Pressed)).redraw);
            assert!(route(&mut input, now, mouse_event(MouseButton::Left, Pressed)).redraw);
            assert_eq!(input.pressed.as_ref().map(|p| p.control), Some(expected));
            // Cancel the press before it can invoke the control.
            route(&mut input, now, WindowEvent::Focused(false));
        }
        keyboard_event(&mut input, now, KeyCode::KeyR, Pressed, false);
    }
}

#[test]
fn desktop_mouse_drag_captures_outside_wheel_and_scroll_resets() {
    use ElementState::*;
    use TouchPhase::*;
    let now = Instant::now();
    let mut input = connected_input(now);
    route(&mut input, now, cursor(113., 258.));
    let line = |y, phase| scroll(MouseScrollDelta::LineDelta(0., y), phase);
    let pixel = |y| {
        scroll(
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(0., y)),
            Moved,
        )
    };
    assert!(!route(&mut input, now, line(-0.75, Moved)).redraw);
    assert!(!route(&mut input, now, line(0.5, Started)).redraw);
    assert!(
        route_at_size(
            &mut input,
            now,
            pixel(32.),
            PhysicalSize::new(WIDTH, HEIGHT)
        )
        .redraw
    );
    assert_eq!(input.live.as_ref().unwrap().steps, -1);
    route(&mut input, now, line(-0.75, Moved));
    route(&mut input, now, cursor(500., 258.));
    assert!(!route(&mut input, now, line(-2., Moved)).redraw);
    route(&mut input, now, cursor(113., 258.));
    assert!(!route(&mut input, now, line(-0.75, Moved)).redraw);
    let before_drag = input.live.as_ref().unwrap().steps;
    route(&mut input, now, mouse_event(MouseButton::Left, Pressed));
    let dragged = route(&mut input, now, cursor(500., 274.));
    assert_eq!(dragged.cursor, Some(CursorIcon::Default));
    assert!(dragged.redraw);
    assert_eq!(input.live.as_ref().unwrap().steps, 1);
    assert_eq!(
        input.wait(),
        ControlFlow::WaitUntil(now + LIVE_POLL_INTERVAL)
    );
    let after_drag = input.live.as_ref().unwrap().steps;
    assert_ne!(after_drag, before_drag);
    route(
        &mut input,
        now + input::HOLD,
        mouse_event(MouseButton::Left, Released),
    );
    assert_eq!(input.live.as_ref().unwrap().steps, after_drag);
}

#[test]
fn focus_loss_mutes_a_running_firmware_session() {
    let folder = std::env::temp_dir().join(format!("echolab-nano-focus-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("menu");
    let mut rx = vec![0; 0x404];
    for (index, word) in rx[..0x400].chunks_exact_mut(4).enumerate() {
        let value: u32 = match index {
            0 => 0x0300_4000,
            7 | 8 | 9 | 10 | 13 => 0,
            _ => 0x0305_0401,
        };
        word.copy_from_slice(&value.to_le_bytes());
    }
    rx[0x400..].copy_from_slice(&[0x00, 0xbf, 0xfe, 0xe7]);
    std::fs::write(&path, &rx).unwrap();
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    input.start_firmware(&[path], &[], now);
    std::fs::remove_dir_all(folder).unwrap();
    input.dispatch(Event::Play);
    let running = input.firmware.running.as_ref().unwrap();
    assert!(running.audio_enabled());
    assert!(!running.host_muted());
    route(&mut input, now, WindowEvent::Focused(false));
    let running = input.firmware.running.as_ref().unwrap();
    assert!(!running.audio_enabled());
    assert!(running.host_muted());
}
