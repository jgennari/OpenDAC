use super::*;
use echolab::signal::Signal;
use std::cell::Cell;

#[test]
fn standalone_usb_modes_show_device_only_and_back_returns_to_the_menu() {
    use Event::*;
    use echolab::ui::UsbMode;

    let mut sim = Instrument::<MockSound>::default();
    sim.standalone();
    let mut expected = Ui::standalone();
    expected.enable_usb();

    for event in [Back, Rotate(2), Select] {
        sim.input(event);
        expected.input(event);
    }
    for (steps, mode) in [
        (0, UsbMode::LiveControl),
        (1, UsbMode::Dac),
        (1, UsbMode::File),
    ] {
        for event in [Rotate(steps), Select] {
            sim.input(event);
            expected.input(event);
        }
        assert_eq!(sim.ui.usb_mode(), mode);
        assert_eq!(sim.state(), State::Stopped);

        let mut frame = Framebuffer::default();
        expected.render(&mut frame);
        assert_ne!(frame, sim.frame());
        expected.set_usb_status(mode, UsbStatus::DeviceOnly);
        expected.render(&mut frame);
        assert_eq!(frame, sim.frame());

        sim.input(Back);
        expected.input(Back);
        assert_eq!(sim.ui.usb_mode(), UsbMode::LiveControl);
        expected.render(&mut frame);
        assert_eq!(frame, sim.frame());
    }
}

struct MockSound {
    signal: Signal,
    active: Rc<Cell<bool>>,
    pitch: Cell<u32>,
    disconnected: bool,
}
impl Sound for MockSound {
    fn start(signal: Signal) -> Result<Self, String> {
        Ok(Self {
            signal,
            active: Rc::new(Cell::new(true)),
            pitch: Cell::new(440),
            disconnected: false,
        })
    }
    fn retune(&self, hz: u32) {
        self.pitch.set(hz);
    }
    fn playing(&self) -> Result<bool, String> {
        if self.disconnected {
            return Err("output disconnected".into());
        }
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
    for event in [
        Back,
        Rotate(2),
        Select,
        Select,
        Rotate(1),
        Select,
        Back,
        Rotate(2),
        Select,
        Select,
    ] {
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

use winit::dpi::PhysicalPosition;
use winit::event::DeviceId;
use winit::keyboard::ModifiersState;

fn route(input: &mut DesktopInput<MockSound>, now: Instant, event: WindowEvent) -> WindowResponse {
    route_at_size(input, now, event, PhysicalSize::new(WIDTH, HEIGHT))
}

fn route_at_size(
    input: &mut DesktopInput<MockSound>,
    now: Instant,
    event: WindowEvent,
    size: PhysicalSize<u32>,
) -> WindowResponse {
    input.window_event(event, now, || size, || 2.)
}

// Winit's KeyEvent has a private platform payload. Exercise the same
// physical-key fields the window handler forwards to the router.
fn key(
    input: &mut DesktopInput<MockSound>,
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

fn mouse(button: MouseButton, state: ElementState) -> WindowEvent {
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
    let mut input = DesktopInput::<MockSound>::new(now);
    route(
        &mut input,
        now,
        WindowEvent::ModifiersChanged(ModifiersState::SUPER.into()),
    );
    for shortcut in [KeyR, KeyW, Space] {
        assert!(!key(&mut input, now, shortcut, Pressed, false).redraw);
        assert!(!key(&mut input, now, shortcut, Released, false).redraw);
    }
    assert_eq!(input.orientation, Orientation::WheelLeft);
    for (state, repeat) in [(Pressed, false), (Pressed, true), (Released, false)] {
        key(&mut input, now, ArrowRight, state, repeat);
    }
    assert_eq!(input.instrument.steps, 2);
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
    assert_eq!(input.instrument.steps, 2);
}

#[test]
fn desktop_mouse_hits_distinct_controls_in_both_orientations() {
    use ElementState::*;
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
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
            assert!(!route(&mut input, now, mouse(MouseButton::Right, Pressed)).redraw);
            assert!(route(&mut input, now, mouse(MouseButton::Left, Pressed)).redraw);
            assert_eq!(input.pressed.as_ref().map(|p| p.control), Some(expected));
            // Cancel the press before it can invoke the control.
            route(&mut input, now, WindowEvent::Focused(false));
        }
        key(&mut input, now, KeyCode::KeyR, Pressed, false);
    }
}

#[test]
fn desktop_mouse_drag_captures_outside_wheel_and_scroll_resets() {
    use ElementState::*;
    use TouchPhase::*;
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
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
    assert!(route(&mut input, now, pixel(32.)).redraw);
    assert_eq!(input.instrument.steps, -1);
    route(&mut input, now, line(-0.75, Moved));
    route(&mut input, now, cursor(500., 258.));
    assert!(!route(&mut input, now, line(-2., Moved)).redraw);
    route(&mut input, now, cursor(113., 258.));
    assert!(!route(&mut input, now, line(-0.75, Moved)).redraw);
    let before_drag = input.instrument.frame();
    route(&mut input, now, mouse(MouseButton::Left, Pressed));
    let dragged = route(&mut input, now, cursor(500., 274.));
    assert_eq!(dragged.cursor, Some(CursorIcon::Default));
    assert!(dragged.redraw);
    assert_eq!(input.instrument.steps, 1);
    assert_eq!(input.wait(), ControlFlow::Wait);
    let after_drag = input.instrument.frame();
    assert_ne!(after_drag, before_drag);
    route(
        &mut input,
        now + input::HOLD,
        mouse(MouseButton::Left, Released),
    );
    assert_eq!(input.instrument.frame(), after_drag);
}

#[test]
fn desktop_mouse_play_release_requires_matching_control_and_stops_on_press() {
    use ElementState::*;
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    let left = |state| mouse(MouseButton::Left, state);
    route(&mut input, now, cursor(293., 111.));
    route(&mut input, now, left(Pressed));
    assert_eq!(input.instrument.state(), State::Stopped);
    route(&mut input, now, cursor(512., 111.));
    route(&mut input, now, left(Released));
    assert_eq!(input.instrument.state(), State::Stopped);
    route(&mut input, now, cursor(293., 111.));
    route(&mut input, now, left(Pressed));
    key(&mut input, now, KeyCode::Space, Released, false);
    assert_eq!(input.instrument.state(), State::Stopped);
    route(&mut input, now, left(Released));
    assert_eq!(input.instrument.state(), State::Playing);
    route(&mut input, now, left(Pressed));
    assert_eq!(input.instrument.state(), State::Stopped);
    route(&mut input, now, left(Released));
    assert_eq!(input.instrument.state(), State::Stopped);
}

#[test]
fn desktop_hold_fires_once_and_rotation_cancels_until_a_fresh_press() {
    use ElementState::*;
    use KeyCode::*;
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    let home = input.instrument.frame();
    key(&mut input, now, Enter, Pressed, false);
    assert_eq!(input.wait(), ControlFlow::WaitUntil(now + input::HOLD));
    key(&mut input, now, NumpadEnter, Released, false);
    assert_eq!(input.instrument.frame(), home);
    key(&mut input, now, Enter, Released, false);
    assert_ne!(input.instrument.frame(), home);

    key(&mut input, now, Enter, Pressed, false);
    let deadline = now + input::HOLD;
    assert!(!input.tick(deadline - Duration::from_millis(1)));
    assert!(input.tick(deadline));
    assert_eq!(input.instrument.frame(), home);
    assert_eq!(input.wait(), ControlFlow::Wait);
    assert!(!input.tick(deadline + Duration::from_millis(1)));
    key(&mut input, deadline, Enter, Released, false);
    assert_eq!(input.instrument.frame(), home);

    key(&mut input, deadline, Enter, Pressed, false);
    route(&mut input, deadline, cursor(113., 258.));
    route(
        &mut input,
        deadline,
        scroll(MouseScrollDelta::LineDelta(0., -0.75), TouchPhase::Moved),
    );
    let rotated = key(&mut input, deadline, KeyR, Pressed, false);
    assert!(rotated.redraw);
    assert_eq!(rotated.cursor, Some(CursorIcon::Default));
    assert_eq!(input.orientation, Orientation::WheelRight);
    assert_eq!(input.scroll, 0.);
    key(&mut input, deadline, KeyR, Pressed, true);
    assert_eq!(input.orientation, Orientation::WheelRight);
    key(&mut input, deadline, Enter, Pressed, true);
    assert_eq!(input.wait(), ControlFlow::Wait);
    key(&mut input, deadline, Enter, Released, false);
    assert_eq!(input.instrument.frame(), home);

    let (x, y) = panel::CENTER;
    let hover = route(&mut input, deadline, cursor(f64::from(x), f64::from(y)));
    assert_eq!(hover.cursor, Some(CursorIcon::Grab));
    let left = |state| mouse(MouseButton::Left, state);
    for state in [Pressed, Released, Pressed] {
        route(&mut input, deadline, left(state));
    }
    assert_ne!(input.instrument.frame(), home);
    route(&mut input, deadline + input::HOLD, left(Released));
    assert_eq!(input.instrument.frame(), home);
}

#[test]
fn desktop_focus_loss_clears_held_input_and_stops_playback() {
    use ElementState::*;
    use KeyCode::*;
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    key(&mut input, now, Space, Pressed, false);
    key(&mut input, now, Space, Released, false);
    let Player::Playing(sound) = &input.instrument.player else {
        panic!("no sound")
    };
    let active = sound.active.clone();
    route(&mut input, now, cursor(113., 258.));
    route(
        &mut input,
        now,
        scroll(MouseScrollDelta::LineDelta(0., -0.75), TouchPhase::Moved),
    );
    route(
        &mut input,
        now,
        WindowEvent::ModifiersChanged(ModifiersState::ALT.into()),
    );
    key(&mut input, now, Enter, Pressed, false);
    let home = input.instrument.frame();
    assert!(route(&mut input, now, WindowEvent::Focused(false)).redraw);
    assert!(!active.get());
    assert_eq!(input.wait(), ControlFlow::Wait);
    assert!(!input.tick(now + input::HOLD));
    key(&mut input, now + input::HOLD, Enter, Released, false);
    assert_eq!(input.instrument.frame(), home);
    assert_eq!(input.scroll, 0.);
    key(&mut input, now + input::HOLD, KeyR, Pressed, false);
    assert_eq!(input.orientation, Orientation::WheelRight);
}

#[test]
fn desktop_timeout_redraws_stops_sound_and_consumes_first_wake_input() {
    use ElementState::*;
    use KeyCode::*;
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    for button in [
        Escape,
        BracketRight,
        BracketRight,
        Enter,
        Enter,
        BracketRight,
        Enter,
        Escape,
        BracketRight,
        BracketRight,
        Enter,
        Enter,
    ] {
        key(&mut input, now, button, Pressed, false);
        key(&mut input, now, button, Released, false);
    }
    let blank = now + Duration::from_secs(15);
    assert_eq!(input.wait(), ControlFlow::WaitUntil(blank));
    key(&mut input, now, Space, Pressed, false);
    key(&mut input, now, Space, Released, false);
    assert_eq!(
        input.wait(),
        ControlFlow::WaitUntil(now + Duration::from_millis(40))
    );
    assert!(!input.tick(blank - Duration::from_millis(1)));
    assert!(input.tick(blank));
    assert!(input.instrument.ui.asleep());
    assert_eq!(input.instrument.state(), State::Stopped);
    assert_eq!(input.wait(), ControlFlow::Wait);
    for expected in [State::Stopped, State::Playing] {
        key(&mut input, blank, Space, Pressed, false);
        key(&mut input, blank, Space, Released, false);
        assert!(!input.instrument.ui.asleep());
        assert_eq!(input.instrument.state(), expected);
    }
    assert!(route(&mut input, blank, WindowEvent::CloseRequested).exit);
    assert_eq!(input.instrument.state(), State::Stopped);
}

#[test]
fn asynchronous_queue_failure_redraws_once_and_allows_restart() {
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    input.instrument.input(Event::Play);
    let Player::Playing(sound) = &mut input.instrument.player else {
        panic!("signal did not start")
    };
    sound.disconnected = true;
    assert!(input.tick(now));
    assert_eq!(input.instrument.state(), State::Failed);
    assert_eq!(input.wait(), ControlFlow::Wait);
    assert!(!input.tick(now));
    input.instrument.input(Event::Play);
    assert_eq!(input.instrument.state(), State::Playing);
}

#[test]
fn music_output_clock_drives_redraw_without_an_audio_device() {
    struct Clock(u32);

    impl MusicOutput for Clock {
        fn open(_: &std::path::Path, _: u8) -> Result<Self, String> {
            Ok(Self(0))
        }

        fn pause(&mut self) -> Result<bool, String> {
            Ok(true)
        }

        fn resume(&mut self) -> Result<(), String> {
            Ok(())
        }

        fn running(&self) -> Result<bool, String> {
            Ok(true)
        }

        fn progress(&self) -> Option<(u32, u32)> {
            Some((self.0, 90 * 60_000))
        }
    }

    let now = Instant::now();
    let mut sim = Instrument::<MockSound, Clock>::default();
    sim.standalone();
    let directory = echolab::ui::Directory::Loaded {
        folders: 0,
        tracks: 1,
    };
    sim.ui.set_card_status(directory);
    sim.ui.set_music_directory(directory, false, 0, 1);
    sim.ui.input(Event::Select);
    sim.ui.take_music();
    sim.music = Some(Clock(0));
    assert!(sim.refresh_playback(now));
    let first = sim.frame();
    assert!(!sim.refresh_playback(now));

    sim.music.as_mut().unwrap().0 = 3_723_500;
    assert!(sim.refresh_playback(now));
    assert_ne!(sim.frame(), first);

    sim.input(Event::Play);
    let paused = sim.frame();
    assert!(!sim.refresh_playback(now + Duration::from_secs(10)));
    assert_eq!(sim.frame(), paused);
}

#[test]
fn dropping_a_folder_stops_signal_and_focus_loss_releases_paused_music() {
    use std::fs;
    let folder = std::env::temp_dir().join(format!("echolab-drop-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("sample.wav"), []).unwrap();
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    input.instrument.input(Event::Play);
    let Player::Playing(sound) = &input.instrument.player else {
        panic!("signal did not start")
    };
    let active = sound.active.clone();
    key(
        &mut input,
        now,
        KeyCode::Enter,
        ElementState::Pressed,
        false,
    );
    assert!(route(&mut input, now, WindowEvent::DroppedFile(folder.clone())).redraw);
    assert!(!active.get());
    assert!(input.pressed.is_none());
    assert!(input.instrument.ui.music_selected());
    input.instrument.settle_library();
    input.instrument.input(Event::Select);
    input.instrument.input(Event::Select);
    input.instrument.settle_library();
    assert_eq!(
        input.instrument.library.title(&input.instrument.ui),
        "sample.wav"
    );
    for state in [State::Playing, State::Paused] {
        key(
            &mut input,
            now,
            KeyCode::Space,
            ElementState::Pressed,
            false,
        );
        key(
            &mut input,
            now,
            KeyCode::Space,
            ElementState::Released,
            false,
        );
        assert_eq!(input.instrument.state(), state);
    }
    assert!(route(&mut input, now, WindowEvent::Focused(false)).redraw);
    assert!(input.instrument.music.is_none());
    assert_eq!(input.instrument.ui.transport(), Some(Transport::Ready));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn bench_playback_updates_the_oled_through_completion_and_resets_on_stop() {
    let now = Instant::now();
    let mut input = DesktopInput::<MockSound>::new(now);
    input.instrument.standalone();
    for event in [
        Event::Back,
        Event::Rotate(1),
        Event::Select,
        Event::Rotate(6),
        Event::Select,
    ] {
        input.instrument.input_at(event, now);
    }
    let ready = input.instrument.frame();
    input.dispatch(Event::Play, now);
    let Player::Playing(sound) = &input.instrument.player else {
        panic!("Bench Test did not start");
    };
    assert_eq!(sound.signal, Signal::BenchTest);
    let active = sound.active.clone();
    let started = input.instrument.frame();
    assert_ne!(started, ready);
    assert!(!input.tick(now + Duration::from_millis(99)));

    let running = now + Duration::from_secs(7);
    assert!(input.tick(running));
    let progress = input.instrument.frame();
    assert_ne!(progress, started);
    assert!(!input.tick(running + Duration::from_millis(1)));

    let done = now + Duration::from_millis(u64::from(BENCH_DURATION_MS));
    assert!(input.tick(done));
    let draining = input.instrument.frame();
    active.set(false);
    assert!(input.tick(done));
    let complete = input.instrument.frame();
    assert_ne!(complete, draining);
    assert_ne!(complete, ready);
    assert!(!input.tick(done));

    input.dispatch(Event::Play, done);
    assert_eq!(input.instrument.frame(), started);
    input.dispatch(Event::Play, done);
    assert_eq!(input.instrument.frame(), ready);
    assert_eq!(input.instrument.state(), State::Stopped);
}
