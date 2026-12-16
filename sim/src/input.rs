use super::panel::{CENTER, Control};
use echolab::ui::Event;
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

pub const HOLD: Duration = Duration::from_millis(550);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Mouse,
    Key(KeyCode),
}

pub struct Press {
    pub source: Source,
    pub control: Control,
    start: Instant,
    consumed: bool,
    previous: (f32, f32),
    angular: bool,
    remainder: f32,
}
impl Press {
    pub fn new(control: Control, source: Source, pos: (f32, f32), start: Instant) -> Self {
        Self {
            control,
            source,
            start,
            consumed: false,
            previous: pos,
            angular: (pos.0 - CENTER.0).hypot(pos.1 - CENTER.1) > 45.,
            remainder: 0.,
        }
    }
    pub fn drag(&mut self, pos: (f32, f32)) -> Option<Event> {
        if self.source != Source::Mouse || self.control != Control::Wheel {
            return None;
        }
        let old = std::mem::replace(&mut self.previous, pos);
        let detents = if self.angular {
            let angle = |(x, y): (f32, f32)| (y - CENTER.1).atan2(x - CENTER.0);
            let delta = (angle(pos) - angle(old) + PI).rem_euclid(TAU) - PI;
            delta * 60. / TAU
        } else {
            (old.1 - pos.1) / 8.
        };
        let event = accumulate(&mut self.remainder, detents);
        self.consumed |= event.is_some();
        event
    }
    pub fn deadline(&self) -> Option<Instant> {
        (self.control == Control::Wheel && !self.consumed).then(|| self.start + HOLD)
    }
    pub fn hold(&mut self, now: Instant) -> Option<Event> {
        if self.deadline().is_some_and(|deadline| now >= deadline) {
            self.consumed = true;
            return Some(Event::Back);
        }
        None
    }
    pub fn release(mut self, now: Instant) -> Option<Event> {
        if self.consumed {
            return None;
        }
        self.hold(now).or(Some(match self.control {
            Control::Wheel => Event::Select,
            Control::Play => Event::Play,
            Control::Export => Event::Export,
            Control::Previous => Event::Previous,
            Control::Next => Event::Next,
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
    #[test]
    fn hold_suppresses_select_even_with_late_timer() {
        let t = Instant::now();
        let wheel = || Press::new(Control::Wheel, Source::Mouse, CENTER, t);
        let mut p = wheel();
        assert_eq!(p.hold(t + HOLD), Some(Event::Back));
        assert_eq!(p.hold(t + HOLD), None);
        assert_eq!(p.release(t + HOLD), None);
        assert_eq!(wheel().release(t + HOLD), Some(Event::Back));
        assert_eq!(wheel().release(t), Some(Event::Select));
    }
    #[test]
    fn rim_drag_crosses_angle_wrap_without_selecting() {
        let t = Instant::now();
        let mut p = Press::new(
            Control::Wheel,
            Source::Mouse,
            (CENTER.0 - 80., CENTER.1 + 5.),
            t,
        );
        assert_eq!(
            p.drag((CENTER.0 - 80., CENTER.1 - 5.)),
            Some(Event::Rotate(1))
        );
        assert_eq!(p.release(t), None);
    }
    #[test]
    fn partial_steps_accumulate() {
        let mut r = 0.;
        assert_eq!(accumulate(&mut r, 0.75), None);
        assert_eq!(accumulate(&mut r, 2.5), Some(Event::Rotate(3)));
        assert_eq!(accumulate(&mut r, -1.25), Some(Event::Rotate(-1)));
    }
}
