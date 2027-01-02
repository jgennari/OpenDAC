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

impl DeviceTransport for Rc<RefCell<Device>> {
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
    fn status(&self) -> device::Status {
        if self.connected() {
            device::Status::Connected(3)
        } else {
            device::Status::Message("Disconnected")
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
fn firmware_image_filter_accepts_img_case_insensitively() {
    use std::path::Path;

    for name in ["firmware.img", "firmware.IMG", "firmware.ImG"] {
        assert!(firmware_ui::local::is_image(Path::new(name)));
    }
    assert!(!firmware_ui::local::is_image(Path::new("firmware.img.zip")));
}

#[test]
fn cli_firmware_paths_boot_and_cycle_with_device_available() {
    let folder = std::env::temp_dir().join(format!("opendac-nano-ui-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let first = folder.join("player");
    assert!(firmware_ui::local::is_image(&folder.join("menu")));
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
    input.enter_device(Box::new(device), now);
    assert!(input.firmware.running.is_none());
    input.enter_emulator(now);
    assert!(input.firmware.status().unwrap().contains("1 of 2"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "requires a local OpenDAC player slot and a prior player image"]
fn desktop_release_player_import_rollback_restore() {
    use opendac::ui::Ui;

    let player = |variable| {
        let path = PathBuf::from(
            std::env::var_os(variable)
                .unwrap_or_else(|| panic!("set {variable} to a local player image")),
        );
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("{variable} ({}): {error}", path.display()));
        (path, bytes)
    };
    let (release, release_bytes) = player("OPENDAC_DESKTOP_RELEASE_PLAYER");
    opendac_sim::nano::validate_release_slot(&release_bytes)
        .expect("expected canonical release player slot");
    let (previous, previous_bytes) = player("OPENDAC_DESKTOP_PREVIOUS_PLAYER");
    assert!(
        release_bytes != previous_bytes,
        "supply two distinct release players"
    );

    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb(); // The player includes USB in its Home menu.
    let mut home = Framebuffer::default();
    ui.render(&mut home);
    // Imported binaries may predate the battery indicator.
    let mut battery_home = Framebuffer::default();
    ui.set_battery(opendac::battery::Battery {
        level: Some(3),
        ..Default::default()
    });
    ui.render(&mut battery_home);
    let v073 = include_bytes!("../../src/ui/display/reference/battery-home-sound.mono");
    let v073_home = opendac::device_protocol::framebuffer(&std::array::from_fn(|index| {
        let x = index % 128;
        let page = index / 128;
        (0..8).fold(0, |byte, bit| {
            let row = page * 8 + bit;
            let pixel = (v073[row * 16 + x / 8] >> (7 - x % 8)) & 1;
            byte | (pixel << bit)
        })
    }));
    let blank = Framebuffer::default();
    let mut input = DesktopInput::new(Instant::now());
    let panel = Panel::new(1, input.orientation);
    let blank_panel = panel.draw_nano(&blank, 0, None, false, Loader::Ready);
    let wait_for_home = |input: &mut DesktopInput, phase, path: &std::path::Path, slot| {
        let started = Instant::now();
        let status = format!(
            "Virtual Nano · {slot} · {} · Audio muted until Play",
            path.display()
        );
        assert_eq!(
            input.firmware.status().as_deref(),
            Some(status.as_str()),
            "{phase}"
        );
        assert_eq!(
            input.firmware.running.as_ref().unwrap().frame,
            blank,
            "{phase}: expected a fresh boot"
        );
        loop {
            input.tick(Instant::now());
            assert_eq!(input.firmware.error(), None, "{phase}");
            let guest = input.firmware.running.as_ref().unwrap();
            assert!(guest.deadline().is_some(), "{phase}: guest halted");
            if guest.frame == home || guest.frame == battery_home || guest.frame == v073_home {
                let rendered =
                    panel.draw_nano(&guest.frame, guest.steps, None, false, Loader::Ready);
                assert!(
                    rendered.data() != blank_panel.data(),
                    "{phase}: blank panel"
                );
                eprintln!(
                    "{phase}: {} rendered Home after {:?}",
                    path.display(),
                    started.elapsed()
                );
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "{phase}: {} did not render Home",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    assert!(
        route(
            &mut input,
            Instant::now(),
            WindowEvent::DroppedFile(release.clone())
        )
        .redraw
    );
    wait_for_home(&mut input, "import", &release, "1 of 1");
    assert!(
        route(
            &mut input,
            Instant::now(),
            WindowEvent::DroppedFile(previous.clone())
        )
        .redraw
    );
    wait_for_home(&mut input, "rollback", &previous, "2 of 2");
    key(&mut input, Instant::now(), F6, ElementState::Pressed);
    wait_for_home(&mut input, "restore", &release, "1 of 2");
}

const SELECTOR: (f64, f64) = (130., 39.);
const EMULATOR: (f64, f64) = (130., 84.);
const DEVICE: (f64, f64) = (130., 124.);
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
    move_mouse(&mut input, now, DEVICE);
    assert_eq!(input.cursor_icon(), CursorIcon::Default);
    assert!(!click(&mut input, now, DEVICE).open_device);
    assert!(input.device.is_none());

    let plugged = now + DEVICE_POLL_INTERVAL;
    assert!(
        !input.poll_device(plugged - Duration::from_millis(1), || panic!(
            "polled too soon"
        ))
    );
    assert!(input.poll_device(plugged, || true));
    assert!(input.target().available);
    assert!(!click(&mut input, plugged, DEVICE).open_device);
    assert!(input.device.is_none());

    click(&mut input, plugged, SELECTOR);
    move_mouse(&mut input, plugged, DEVICE);
    assert!(!mouse(&mut input, plugged, Pressed).open_device);
    move_mouse(&mut input, plugged, EMULATOR);
    assert!(!mouse(&mut input, plugged, Released).open_device);
    assert!(input.target().open);

    move_mouse(&mut input, plugged, DEVICE);
    mouse(&mut input, plugged, Pressed);
    let unplugged = plugged + DEVICE_POLL_INTERVAL;
    assert!(input.poll_device(unplugged, || false));
    assert!(!mouse(&mut input, unplugged, Released).open_device);
    assert!(input.device.is_none());

    let restored = unplugged + DEVICE_POLL_INTERVAL;
    assert!(input.poll_device(restored, || true));
    assert!(click(&mut input, restored, DEVICE).open_device);
    assert!(!input.target().open);

    let device = Rc::new(RefCell::new(Device::default()));
    input.enter_device(Box::new(device.clone()), restored);
    assert!(input.target().device_selected);
    assert!(!input.target().available);
    assert!(
        !input.poll_device(restored + DEVICE_POLL_INTERVAL, || panic!(
            "active device session"
        ))
    );
    device.borrow_mut().connected = true;
    let connected = restored + DEVICE_FRAME_POLL_INTERVAL;
    assert!(input.tick(connected));
    assert!(input.target().available);
    device.borrow_mut().connected = false;
    let disconnected = connected + DEVICE_FRAME_POLL_INTERVAL;
    assert!(input.tick(disconnected));
    assert!(input.target().device_selected);
    assert!(!input.target().available);
    click(&mut input, disconnected, SELECTOR);
    click(&mut input, disconnected, EMULATOR);
    assert!(!input.target().device_selected);
}

#[test]
fn target_menu_dismissal_consumes_input_without_activating_controls() {
    use ElementState::{Pressed, Released};
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    click(&mut input, now, SELECTOR);
    key(&mut input, now, ArrowRight, Pressed);
    click(&mut input, now, (827., 405.));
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
    input.enter_device(Box::new(device.clone()), now);
    assert_eq!(input.cursor_icon(), CursorIcon::Pointer);
    mouse(&mut input, now, Pressed);
    move_mouse(&mut input, now, CONFIRM);
    mouse(&mut input, now, Released);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    click(&mut input, now, BOOT);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Confirming);
    mouse(&mut input, now, Released);
    assert_eq!(device.borrow().loader_requests, 0);
    click(&mut input, now, BOOT);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    click(&mut input, now, BOOT);
    click(&mut input, now, CONFIRM);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Requested);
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
    input.enter_device(Box::new(device.clone()), now);
    click(&mut input, now, BOOT);
    key(&mut input, now, Escape, Pressed);
    click(&mut input, now, CONFIRM);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    click(&mut input, now, BOOT);
    route(&mut input, now, WindowEvent::Focused(false));
    click(&mut input, now, CONFIRM);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    click(&mut input, now, BOOT);
    move_mouse(&mut input, now, CONFIRM);
    mouse(&mut input, now, Pressed);
    device.borrow_mut().connected = false;
    mouse(&mut input, now, Released); // Before the next scheduled poll.
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    assert!(input.tick(now + DEVICE_FRAME_POLL_INTERVAL));
    click(&mut input, now + DEVICE_FRAME_POLL_INTERVAL, BOOT);
    assert_eq!(input.cursor_icon(), CursorIcon::Default);
    device.borrow_mut().connected = true;
    let reconnected = now + 2 * DEVICE_FRAME_POLL_INTERVAL;
    assert!(input.tick(reconnected));
    click(&mut input, reconnected, CONFIRM);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    click(&mut input, reconnected, BOOT);
    move_mouse(&mut input, reconnected, CONFIRM);
    mouse(&mut input, reconnected, Pressed);
    device.borrow_mut().connected = false;
    assert!(input.tick(reconnected + DEVICE_FRAME_POLL_INTERVAL));
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Ready);
    assert!(input.pressed.is_none());
    device.borrow_mut().connected = true;
    let reconnected = reconnected + 2 * DEVICE_FRAME_POLL_INTERVAL;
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
    input.enter_device(Box::new(device.clone()), now);
    click(&mut input, now, BOOT);
    click(&mut input, now, CONFIRM);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::QueueFailed);
    click(&mut input, now, CONFIRM);
    click(&mut input, now, BOOT);
    assert_eq!(device.borrow().loader_requests, 1);
    device.borrow_mut().accept_loader = true;
    click(&mut input, now, CONFIRM);
    assert_eq!(input.device.as_ref().unwrap().loader, Loader::Requested);
    assert_eq!(device.borrow().loader_requests, 2);
}

#[test]
fn device_keyboard_mouse_and_hold_route_to_the_device() {
    use ElementState::{Pressed, Released};
    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    let device = Rc::new(RefCell::new(Device {
        connected: true,
        frame: Some(Framebuffer::hello()),
        ..Device::default()
    }));
    input.enter_device(Box::new(device.clone()), now);
    assert!(input.tick(now));
    assert_eq!(input.device.as_ref().unwrap().frame, Framebuffer::hello());
    assert_eq!(
        input.wait(),
        ControlFlow::WaitUntil(now + DEVICE_FRAME_POLL_INTERVAL)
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
            position: PhysicalPosition::new(1007., 258.),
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
    assert!(input.device.is_some());
    click(&mut input, now + input::HOLD, SELECTOR);
    click(&mut input, now + input::HOLD, EMULATOR);
    assert!(input.device.is_none());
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
    input.enter_device(Box::new(device.clone()), now);
    assert!(input.tick(now));
    key(&mut input, now, Enter, ElementState::Pressed);
    device.borrow_mut().connected = false;
    assert!(input.tick(now + DEVICE_FRAME_POLL_INTERVAL));
    let session = input.device.as_ref().unwrap();
    assert_eq!(session.frame, Framebuffer::default());
    assert_eq!(session.status, device::Status::Message("Disconnected"));
    assert!(input.pressed.is_none());
    key(&mut input, now, ArrowRight, ElementState::Pressed);

    device.borrow_mut().connected = true;
    assert!(input.tick(now + 2 * DEVICE_FRAME_POLL_INTERVAL));
    key(&mut input, now, Enter, ElementState::Released);
    assert!(device.borrow().inputs.is_empty());
    device.borrow_mut().frame = Some(Framebuffer::hello());
    assert!(input.tick(now + 3 * DEVICE_FRAME_POLL_INTERVAL));
    assert_eq!(input.device.as_ref().unwrap().frame, Framebuffer::hello());
}

fn connected_input(now: Instant) -> DesktopInput {
    let mut input = DesktopInput::new(now);
    input.enter_device(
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
    assert_eq!(input.orientation, Orientation::WheelRight);
    for (state, repeat) in [(Pressed, false), (Pressed, true), (Released, false)] {
        keyboard_event(&mut input, now, ArrowRight, state, repeat);
    }
    assert_eq!(input.device.as_ref().unwrap().steps, 2);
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
    assert_eq!(input.device.as_ref().unwrap().steps, 2);
}

#[test]
fn desktop_mouse_hits_distinct_controls_in_both_orientations() {
    use ElementState::*;
    let now = Instant::now();
    let mut input = connected_input(now);
    for controls in [
        [(827., 405.), (608., 405.), (704., 405.), (1007., 258.)],
        [(293., 111.), (416., 111.), (512., 111.), (113., 258.)],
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
    route(&mut input, now, cursor(1007., 258.));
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
    assert_eq!(input.device.as_ref().unwrap().steps, -1);
    route(&mut input, now, line(-0.75, Moved));
    route(&mut input, now, cursor(500., 258.));
    assert!(!route(&mut input, now, line(-2., Moved)).redraw);
    route(&mut input, now, cursor(1007., 258.));
    assert!(!route(&mut input, now, line(-0.75, Moved)).redraw);
    let before_drag = input.device.as_ref().unwrap().steps;
    route(&mut input, now, mouse_event(MouseButton::Left, Pressed));
    let dragged = route(&mut input, now, cursor(500., 274.));
    assert_eq!(dragged.cursor, Some(CursorIcon::Default));
    assert!(dragged.redraw);
    assert_eq!(input.device.as_ref().unwrap().steps, 1);
    assert_eq!(
        input.wait(),
        ControlFlow::WaitUntil(now + DEVICE_FRAME_POLL_INTERVAL)
    );
    let after_drag = input.device.as_ref().unwrap().steps;
    assert_ne!(after_drag, before_drag);
    route(
        &mut input,
        now + input::HOLD,
        mouse_event(MouseButton::Left, Released),
    );
    assert_eq!(input.device.as_ref().unwrap().steps, after_drag);
}

#[test]
fn focus_loss_mutes_a_running_firmware_session() {
    let folder = std::env::temp_dir().join(format!("opendac-nano-focus-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("player");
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

#[test]
#[ignore = "real-time qualification requires a linked player image and a release build"]
fn native_running_audio_realtime() {
    use opendac::SAMPLE_RATE;
    use std::{f64::consts::TAU, thread};
    const RATE: usize = SAMPLE_RATE as usize;
    const FREQUENCIES: [usize; 2] = [997, 1499];

    let seconds = match std::env::var("OPENDAC_PLAYBACK_SECONDS") {
        Ok(value) => value.parse::<usize>().expect("invalid playback seconds"),
        Err(std::env::VarError::NotPresent) => 30,
        Err(error) => panic!("invalid playback seconds: {error}"),
    };
    assert!(
        (5..=120).contains(&seconds),
        "playback seconds must be 5–120"
    );
    let tone_frames = RATE * seconds;
    let path = opendac_xtask::player::test_image();
    let firmware = std::fs::read(path).unwrap();
    let mut wav = Vec::with_capacity(44 + tone_frames * 4);
    wav.extend(b"RIFF");
    wav.extend(&(36 + tone_frames as u32 * 4).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(&16u32.to_le_bytes());
    wav.extend(&[1, 0, 2, 0]);
    wav.extend(&SAMPLE_RATE.to_le_bytes());
    wav.extend(&(SAMPLE_RATE * 4).to_le_bytes());
    wav.extend(&[4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(&(tone_frames as u32 * 4).to_le_bytes());
    for i in 0..tone_frames {
        for hz in FREQUENCIES {
            let phase = TAU * ((i % RATE) * hz % RATE) as f64 / RATE as f64;
            wav.extend(&((phase.sin() * 24_000.0) as i16).to_le_bytes());
        }
    }
    let mut nano = opendac_sim::nano::Nano::load(&firmware).unwrap();
    nano.mount(vec![("tone.wav".into(), wav)]).unwrap();

    let now = Instant::now();
    let mut input = DesktopInput::new(now);
    let (running, callback) = firmware_ui::Running::with_virtual_audio(nano, now);
    input.firmware.running = Some(running);
    let mut callback_at = now;
    let mut underruns = 0;
    let mut peak_queue = 0;

    struct Block {
        at: Instant,
        pcm: [[i16; 2]; RATE / 100],
        queued: usize,
        oled_observed_at: Option<Instant>,
    }

    impl Block {
        fn audible(&self) -> bool {
            self.pcm.iter().any(|frame| *frame != [0; 2])
        }
    }

    let screen = |input: &DesktopInput| input.firmware.running.as_ref().unwrap().frame.clone();
    let mut pump = |input: &mut DesktopInput, duration: Duration, gui: bool| {
        let mut blocks = Vec::new();
        let before = gui.then(|| screen(input));
        let end = Instant::now() + duration;
        while Instant::now() < end {
            thread::sleep(callback_at.saturating_duration_since(Instant::now()));
            let (pcm, queued, missed) = callback.render();
            let at = Instant::now();
            underruns = missed;
            peak_queue = peak_queue.max(queued);
            callback_at += Duration::from_millis(10);
            if gui {
                input.tick(Instant::now());
                assert_eq!(input.firmware.error(), None);
            }
            blocks.push(Block {
                at,
                pcm,
                queued,
                oled_observed_at: before
                    .as_ref()
                    .filter(|frame| **frame != screen(input))
                    .map(|_| Instant::now()),
            });
        }
        (blocks, peak_queue, underruns)
    };

    let audible = |blocks: &[Block]| blocks.iter().any(Block::audible);
    let first_audio = |blocks: &[Block], started: Instant| {
        blocks
            .iter()
            .find(|block| block.audible())
            .expect("no audible PCM after playback input")
            .at
            - started
    };
    let silence = |blocks: &[Block], started: Instant| {
        let first_silent = blocks.iter().rposition(Block::audible).map_or(0, |i| i + 1);
        blocks[first_silent].at - started
    };
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let boot_started = Instant::now();
    let blank = Framebuffer::default();
    while screen(&input) == blank && boot_started.elapsed() < Duration::from_secs(8) {
        assert!(!audible(
            &pump(&mut input, Duration::from_millis(100), true).0
        ));
    }
    assert!(
        screen(&input) != blank,
        "guest never reached its boot screen"
    );
    eprintln!(
        "boot screen after {:.3}s",
        boot_started.elapsed().as_secs_f64()
    );
    // Let the initial panel refresh finish before measuring playback inputs.
    assert!(!audible(
        &pump(&mut input, Duration::from_millis(500), true).0
    ));
    for index in 0..2 {
        let before = screen(&input);
        input.dispatch(Event::Select);
        let selected = Instant::now();
        while screen(&input) == before && selected.elapsed() < Duration::from_secs(2) {
            assert!(!audible(
                &pump(&mut input, Duration::from_millis(40), true).0
            ));
        }
        assert!(
            screen(&input) != before,
            "Select {} did not update OLED",
            index + 1
        );
        // Allow the debounced release to settle before the next press.
        assert!(!audible(
            &pump(&mut input, Duration::from_millis(180), true).0
        ));
    }

    let started = Instant::now();
    input.dispatch(Event::Play);
    // Deliberately omit all GUI ticks for the entire first playback.
    let (mut blocks, _, _) = pump(&mut input, Duration::from_secs(2), false);
    let (rest, peak, missed) = pump(
        &mut input,
        Duration::from_millis(seconds as u64 * 1000 - 1050),
        false,
    );
    blocks.extend(rest);
    input.tick(Instant::now());
    assert_eq!(input.firmware.error(), None);

    let onset = ms(first_audio(&blocks, started));
    let pcm: Vec<_> = blocks.iter().flat_map(|block| block.pcm).collect();
    let start = pcm.iter().position(|frame| *frame != [0; 2]).unwrap();
    let end = pcm.iter().rposition(|frame| *frame != [0; 2]).unwrap() + 1;
    let signal = &pcm[start..end];
    let duration = signal.len() as f64 / RATE as f64;
    let frame_drift = signal.len() as i64 - tone_frames as i64;
    let block_frames = RATE / 100;
    let first = start / block_frames;
    let last = (end - 1) / block_frames;
    let wall_drift = ms(blocks[last].at - blocks[first].at) - (last - first) as f64 * 10.0;
    assert!(
        last >= first + 50,
        "audio stopped before a steady queue could be measured"
    );
    let steady = &blocks[first + 25..last - 24];
    let queue_min = steady.iter().map(|block| block.queued).min().unwrap();
    let frequencies = [0, 1].map(|channel| {
        let crossings = signal
            .windows(2)
            .filter(|pair| pair[0][channel] <= 0 && pair[1][channel] > 0)
            .count();
        crossings as f64 / duration
    });

    let [left, right] = frequencies;
    println!(
        "\nOPENDAC_PLAYBACK_V1 seconds={seconds} rate_hz={RATE} onset_ms={onset:.3} \
         onset_frame={start} audible_frames={} frame_drift={frame_drift} wall_drift_ms={wall_drift:.3} \
         underruns={missed} queue_min_frames={queue_min} queue_peak_frames={peak} \
         left_hz={left:.3} right_hz={right:.3}",
        signal.len()
    );
    assert!(start < RATE / 2 && onset < 500.0, "onset exceeded 500 ms");
    assert_eq!(missed, 0, "the 48 kHz callback starved");
    assert!((RATE * 150 / 1000..=RATE * 235 / 1000).contains(&peak));
    assert!(queue_min >= block_frames);
    assert!(
        frame_drift.unsigned_abs() <= RATE as u64 / 100,
        "truncated EOF or duration drift"
    );
    assert!(wall_drift.abs() <= 100.0, "wall-clock callback drift");
    for (channel, hz) in FREQUENCIES.into_iter().enumerate() {
        assert!(
            (frequencies[channel] - hz as f64).abs() < 2.0,
            "channel {channel} frequency"
        );
    }

    let started = Instant::now();
    input.dispatch(Event::Play);
    let restart = ms(first_audio(
        &pump(&mut input, Duration::from_millis(550), true).0,
        started,
    ));
    let started = Instant::now();
    input.dispatch(Event::Rotate(3));
    // A full OLED refresh takes ~556 ms. The wheel can wait for two refreshes.
    let mut wheel = None;
    for _ in 0..12 {
        let (rotating, _, _) = pump(&mut input, Duration::from_millis(100), true);
        assert!(
            audible(&rotating),
            "rotation interrupted playback after restart ({restart:.3} ms)"
        );
        if let Some(observed) = rotating.iter().find_map(|block| block.oled_observed_at) {
            wheel = Some(ms(observed - started));
            break;
        }
    }
    let wheel = wheel.expect("wheel did not affect playback UI");
    let started = Instant::now();
    input.dispatch(Event::Select);
    let (paused, _, _) = pump(&mut input, Duration::from_millis(450), true);
    assert!(
        !audible(&paused[paused.len() - 10..]),
        "wheel click did not silence playback"
    );
    let select_pause = ms(silence(&paused, started));

    let started = Instant::now();
    input.dispatch(Event::Select);
    let select_resume = ms(first_audio(
        &pump(&mut input, Duration::from_millis(550), true).0,
        started,
    ));
    let started = Instant::now();
    input.dispatch(Event::Play);
    let (paused, _, _) = pump(&mut input, Duration::from_millis(400), true);
    assert!(
        !audible(&paused[paused.len() - 10..]),
        "Pause did not silence playback"
    );
    let play_pause = ms(silence(&paused, started));

    let started = Instant::now();
    input.dispatch(Event::Play);
    let play_resume = ms(first_audio(
        &pump(&mut input, Duration::from_millis(400), true).0,
        started,
    ));

    let started = Instant::now();
    input.dispatch(Event::Back);
    let (browsing, _, _) = pump(&mut input, Duration::from_millis(1200), true);
    let back = ms(browsing
        .iter()
        .find_map(|block| block.oled_observed_at)
        .expect("wheel hold did not update OLED")
        - started);
    let started = Instant::now();
    route(&mut input, started, WindowEvent::Focused(false));
    let (muted, control_peak, total_missed) = pump(&mut input, Duration::from_millis(300), true);
    assert!(!audible(&muted), "focus loss leaked queued PCM");
    let focus_mute = ms(silence(&muted, started));
    assert!(!input.firmware.running.as_ref().unwrap().audio_enabled());

    println!(
        "\nOPENDAC_PLAYBACK_CONTROLS_V1 total_underruns={total_missed} total_queue_peak_frames={control_peak} \
         restart_ms={restart:.3} wheel_ms={wheel:.3} select_pause_ms={select_pause:.3} \
         select_resume_ms={select_resume:.3} play_pause_ms={play_pause:.3} play_resume_ms={play_resume:.3} \
         back_ms={back:.3} focus_mute_ms={focus_mute:.3}"
    );
    assert!(
        browsing.chunks(10).all(audible),
        "wheel hold interrupted playback"
    );
    assert_eq!(total_missed, missed, "the callback starved during controls");
    assert!(control_peak <= RATE * 235 / 1000);
    for (name, measured, limit) in [
        ("restart", restart, 550.0),
        ("wheel", wheel, 1200.0),
        ("select pause", select_pause, 350.0),
        ("select resume", select_resume, 550.0),
        ("play pause", play_pause, 300.0),
        ("play resume", play_resume, 400.0),
        ("back", back, 1200.0),
        ("focus mute", focus_mute, 100.0),
    ] {
        assert!(
            measured <= limit,
            "{name}: {measured:.3} ms exceeded {limit} ms"
        );
    }
}

#[test]
fn chassis_rotation_turns_pixels_and_physical_controls_together() {
    let mut pixels = [0; 512];
    pixels[0] = 1;
    let oled = opendac::device_protocol::framebuffer(&pixels);
    let mut view = Orientation::default();
    assert_eq!(view, Orientation::WheelRight);
    assert_eq!(view.guest_frame(&oled), oled);
    assert_eq!(view.guest_input(Event::Rotate(2)), Event::Rotate(2));
    view.toggle();
    assert!(view.guest_frame(&oled).pixel(127, 31));
    assert_eq!(view.guest_input(Event::Rotate(2)), Event::Rotate(-2));
    assert_eq!(view.guest_input(Event::Previous), Event::Next);
    assert_eq!(view.guest_input(Event::Next), Event::Previous);
    assert_eq!(view.guest_input(Event::Play), Event::Play);
    assert_eq!(view.guest_frame(&view.guest_frame(&oled)), oled);
}
