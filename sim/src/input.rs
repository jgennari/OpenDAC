use super::panel::Control;
use opendac::ui::Event;
use web_time::{Duration, Instant};
use winit::keyboard::KeyCode;

pub const HOLD: Duration = Duration::from_millis(550);

#[cfg(not(target_arch = "wasm32"))]
pub enum FirmwareKey {
    Open,
    Next,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn firmware_key(key: KeyCode, pressed: bool) -> Option<FirmwareKey> {
    if !pressed {
        return None;
    }
    match key {
        KeyCode::F5 => Some(FirmwareKey::Open),
        KeyCode::F6 => Some(FirmwareKey::Next),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Mouse,
    Key(KeyCode),
}

#[derive(PartialEq, Eq)]
enum Gesture {
    Pending,
    Turned,
    Held,
}

pub struct Press {
    pub source: Source,
    pub control: Control,
    start: Instant,
    gesture: Gesture,
    previous_y: f32,
    remainder: f32,
}
impl Press {
    pub fn new(control: Control, source: Source, pos: (f32, f32), start: Instant) -> Self {
        Self {
            control,
            source,
            start,
            gesture: Gesture::Pending,
            previous_y: pos.1,
            remainder: 0.,
        }
    }
    pub fn drag(&mut self, pos: (f32, f32)) -> Option<Event> {
        if self.source != Source::Mouse
            || self.control != Control::Wheel
            || self.gesture == Gesture::Held
        {
            return None;
        }
        // Capture continues beyond the frame. Only vertical travel turns the cylinder.
        let old_y = std::mem::replace(&mut self.previous_y, pos.1);
        let detents = (pos.1 - old_y) / 8.;
        let event = accumulate(&mut self.remainder, detents);
        if event.is_some() {
            self.turned();
        }
        event
    }
    pub fn turned(&mut self) {
        if self.control == Control::Wheel && self.gesture == Gesture::Pending {
            self.gesture = Gesture::Turned;
        }
    }
    pub fn deadline(&self) -> Option<Instant> {
        (self.control == Control::Wheel && self.gesture == Gesture::Pending)
            .then(|| self.start + HOLD)
    }
    pub fn hold(&mut self, now: Instant) -> Option<Event> {
        if self.deadline().is_some_and(|deadline| now >= deadline) {
            self.gesture = Gesture::Held;
            return Some(Event::Back);
        }
        None
    }
    pub fn release(mut self, now: Instant) -> Option<Event> {
        if self.gesture != Gesture::Pending {
            return None;
        }
        self.hold(now).or(Some(match self.control {
            Control::Wheel => Event::Select,
            Control::Play => Event::Play,
            Control::Previous => Event::Previous,
            Control::Next => Event::Next,
            Control::BootLoader | Control::CancelLoader => return None,
        }))
    }
}
pub fn accumulate(remainder: &mut f32, delta: f32) -> Option<Event> {
    *remainder += delta;
    let whole = *remainder as i32;
    *remainder -= whole as f32;
    (whole != 0).then_some(Event::Rotate(whole))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{CENTER, Orientation};
    #[test]
    fn hold_suppresses_select_even_with_late_timer() {
        let t = Instant::now();
        let wheel = || Press::new(Control::Wheel, Source::Mouse, CENTER, t);
        let mut p = wheel();
        assert_eq!(p.hold(t + HOLD), Some(Event::Back));
        assert_eq!(p.drag((CENTER.0, CENTER.1 + 24.)), None);
        assert_eq!(p.hold(t + HOLD), None);
        assert_eq!(p.release(t + HOLD), None);
        assert_eq!(wheel().release(t + HOLD), Some(Event::Back));
        assert_eq!(wheel().release(t), Some(Event::Select));
    }
    #[test]
    fn vertical_drag_anywhere_on_wheel_consumes_click_and_hold() {
        let t = Instant::now();
        for (orientation, (x, y)) in [
            (Orientation::WheelLeft, (113., CENTER.1)),
            (Orientation::WheelRight, CENTER),
        ] {
            for start in [y - 82., y, y + 82.] {
                let control = orientation.hit(x, start).unwrap();
                let mut p = Press::new(control, Source::Mouse, (x, start), t);
                assert_eq!(p.drag((x + 80., start)), None);
                assert_eq!(p.drag((x, start - 5.)), None);
                assert_eq!(p.drag((x, start - 24.)), Some(Event::Rotate(-3)));
                assert_eq!(p.drag((x, start - 16.)), Some(Event::Rotate(1)));
                assert_eq!(p.deadline(), None);
                assert_eq!(p.hold(t + HOLD), None);
                assert_eq!(p.release(t + HOLD), None);
            }
        }
    }
    #[test]
    fn minor_motion_keeps_click_and_only_mouse_wheel_can_drag() {
        let t = Instant::now();
        let mut wheel = Press::new(Control::Wheel, Source::Mouse, CENTER, t);
        assert_eq!(wheel.drag((CENTER.0, CENTER.1 + 2.)), None);
        assert_eq!(wheel.release(t), Some(Event::Select));
        for (control, source) in [
            (Control::Wheel, Source::Key(KeyCode::Enter)),
            (Control::Previous, Source::Mouse),
        ] {
            assert_eq!(Press::new(control, source, CENTER, t).drag((0., 0.)), None);
        }
    }
    #[test]
    fn partial_steps_accumulate() {
        let mut r = 0.;
        assert_eq!(accumulate(&mut r, 0.75), None);
        assert_eq!(accumulate(&mut r, 2.5), Some(Event::Rotate(3)));
        assert_eq!(accumulate(&mut r, -1.25), Some(Event::Rotate(-1)));
    }
}
