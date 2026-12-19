//! Offline Echo Nano controls. See docs/controls.md for wiring evidence and assumptions.

use echolab::ui::Event;

const DEBOUNCE_US: u64 = 10_000;
const HOLD_US: u64 = 550_000;

/// Logical levels. Normalize button polarity before sampling.
#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    pub a: bool,
    pub b: bool,
    pub wheel: bool,
    pub previous: bool,
    pub next: bool,
    pub play: bool,
}

impl Inputs {
    /// Decode both phases from one GPIO2 external port snapshot (1.6.0).
    pub fn with_gpio2(mut self, snapshot: u32) -> Self {
        self.a = snapshot & (1 << 14) != 0;
        self.b = snapshot & (1 << 15) != 0;
        self
    }
}

#[derive(Default)]
struct Encoder {
    last: Option<u8>,
    steps: i8,
    half_step: bool,
}

impl Encoder {
    fn turn(&mut self, a: bool, b: bool) -> Option<Event> {
        // Gray code to position in the cycle 00, 01, 11, 10.
        let phase = (u8::from(a) << 1) | u8::from(a ^ b);
        let last = self.last.replace(phase)?;
        match (phase + 4 - last) % 4 {
            0 => return None,
            1 => self.steps += 1,
            3 => self.steps -= 1,
            // A skipped state has ambiguous direction. Forget partial travel.
            _ => self.steps = 0,
        }
        let edges = if self.half_step { 2 } else { 4 };
        if self.steps.abs() == edges {
            let event = Event::Rotate(i32::from(self.steps.signum()));
            self.steps = 0;
            return Some(event);
        }
        None
    }
}

#[derive(Default)]
struct Button {
    raw: bool,
    changed: u64,
    down: bool,
}

impl Button {
    /// Return the timestamp of the first sample of a newly confirmed edge.
    fn edge(&mut self, now: u64, raw: bool) -> Option<u64> {
        if raw != self.raw {
            self.raw = raw;
            self.changed = now;
        }
        if self.down != raw && now - self.changed >= DEBOUNCE_US {
            self.down = raw;
            Some(self.changed)
        } else {
            None
        }
    }

    fn deadline(&self) -> Option<u64> {
        (self.raw != self.down).then(|| self.changed.saturating_add(DEBOUNCE_US))
    }
}

/// Select according to the capabilities of the board adapter.
#[derive(Clone, Copy, Debug)]
pub enum Wake {
    /// Sample at the inferred stock interval even with the display off.
    Poll,
    /// Requires reliable capture of every phase and button edge during sleep.
    Edges,
}

/// Keep across sleeps. All timestamps are monotonic microseconds including sleep.
#[derive(Default)]
pub struct Controls {
    encoder: Encoder,
    wheel: Button,
    pressed: Option<u64>,
    dragged: bool,
    keys: [Button; 3],
}

impl Controls {
    /// Decode two quadrature edges per detent instead of the default four.
    pub fn two_edges_per_detent() -> Self {
        let mut controls = Self::default();
        controls.encoder.half_step = true;
        controls
    }

    /// Call on each capture and timer expiry. Deliver simultaneous events in order.
    pub fn sample(&mut self, now_us: u64, input: Inputs, mut emit: impl FnMut(Event)) {
        let turn = self.encoder.turn(input.a, input.b);
        if !self.wheel.down && !input.wheel {
            self.dragged = false;
        }
        if let Some(event) = turn {
            emit(event);
            self.dragged |= self.wheel.down || input.wheel;
        }

        if let Some(at) = self.wheel.edge(now_us, input.wheel) {
            if self.wheel.down {
                self.pressed = Some(at);
            } else {
                if let Some(start) = self.pressed.take()
                    && !self.dragged
                {
                    // Classify at release onset, excluding release debounce time.
                    emit(if at - start >= HOLD_US {
                        Event::Back
                    } else {
                        Event::Select
                    });
                }
                self.dragged = false;
            }
        }
        if let Some(deadline) = self.hold_deadline()
            && now_us >= deadline
        {
            self.pressed = None;
            emit(Event::Back);
        }

        let keys = [
            (input.previous, Event::Previous),
            (input.next, Event::Next),
            (input.play, Event::Play),
        ];
        for (key, (raw, event)) in self.keys.iter_mut().zip(keys) {
            if key.edge(now_us, raw).is_some() && !key.down {
                emit(event);
            }
        }
    }

    fn hold_deadline(&self) -> Option<u64> {
        if self.wheel.raw && !self.dragged {
            self.pressed.map(|start| start.saturating_add(HOLD_US))
        } else {
            None
        }
    }

    /// Earliest absolute timer alarm after sampling at `now_us`, including the
    /// caller's earliest UI/audio deadline. None permits waiting for edges alone.
    pub fn next_alarm_us(&self, now_us: u64, wake: Wake, other_us: Option<u64>) -> Option<u64> {
        let poll = matches!(wake, Wake::Poll).then(|| now_us.saturating_add(400));
        self.keys
            .iter()
            .filter_map(Button::deadline)
            .chain(self.wheel.deadline())
            .chain(self.hold_deadline())
            .chain(poll)
            .chain(other_us)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::*;
    use echolab::ui::Ui;

    const UP: Inputs = Inputs {
        a: false,
        b: false,
        wheel: false,
        previous: false,
        next: false,
        play: false,
    };
    const DOWN: Inputs = Inputs { wheel: true, ..UP };

    fn check(c: &mut Controls, now: u64, input: Inputs, expected: &[Event]) {
        let mut events = expected.iter();
        c.sample(now, input, |event| assert_eq!(events.next(), Some(&event)));
        assert_eq!(events.next(), None);
    }

    #[test]
    fn first_sample_seeds_any_phase_and_unrelated_bits_are_ignored() {
        for start in 0..4 {
            let mut c = Controls::default();
            let cycle = [0, 2, 3, 1];
            for i in 0..=4 {
                let bits = (cycle[(start + i) % 4] << 14) | 0xffff_3fff;
                check(
                    &mut c,
                    i as u64,
                    UP.with_gpio2(bits),
                    if i == 4 { &[Rotate(1)] } else { &[] },
                );
            }
        }
    }

    #[test]
    fn two_edges_per_detent_in_both_directions_with_bounce_and_skips() {
        let mut c = Controls::two_edges_per_detent();
        let trace = [0, 2, 0, 2, 3, 1, 0, 1, 3, 2, 0, 2, 1, 0, 2];
        for (i, bits) in trace.into_iter().enumerate() {
            let expected: &[Event] = match i {
                4 | 6 | 14 => &[Rotate(1)],
                8 | 10 => &[Rotate(-1)],
                _ => &[],
            };
            check(&mut c, i as u64, UP.with_gpio2(bits << 14), expected);
        }
    }

    #[test]
    fn duplicate_bounce_partial_reversal_and_skipped_phase() {
        let mut c = Controls::default();
        // First full turn, reverse midway through a second, then lose two edges.
        let trace = [
            0, 2, 2, 0, 2, 3, 1, 0, 2, 3, 2, 0, 1, 3, 2, 0, 2, 1, 0, 2, 3, 1,
        ];
        for (i, bits) in trace.into_iter().enumerate() {
            let expected: &[Event] = match i {
                7 | 21 => &[Rotate(1)],
                15 => &[Rotate(-1)],
                _ => &[],
            };
            check(&mut c, i as u64, UP.with_gpio2(bits << 14), expected);
        }
    }

    #[test]
    fn bounce_on_both_edges_and_short_glitches() {
        let mut c = Controls::default();
        for (ms, input) in [
            (0, DOWN),
            (9, UP),
            (22, DOWN),
            (24, UP),
            (26, DOWN),
            (35, DOWN),
            (36, DOWN),
            (44, UP),
            (49, DOWN),
            (50, UP),
            (59, UP),
        ] {
            check(&mut c, ms * 1000, input, &[]);
        }
        check(&mut c, 60_000, UP, &[Select]);
        check(&mut c, 800_000, UP, &[]);
    }

    #[test]
    fn release_before_or_at_threshold_even_when_timer_is_late() {
        for (release, event) in [(549_999, Select), (550_000, Back), (800_000, Back)] {
            let mut c = Controls::default();
            check(&mut c, 0, DOWN, &[]);
            check(&mut c, 10_000, DOWN, &[]);
            check(&mut c, release, UP, &[]);
            assert_eq!(
                c.next_alarm_us(release, Wake::Edges, None),
                Some(release + 10_000)
            );
            check(&mut c, release + 10_000, UP, &[event]);
        }
    }

    #[test]
    fn turning_during_press_consumes_click_and_hold() {
        let mut c = Controls::default();
        for (i, bits) in [0, 2, 3, 1, 0].into_iter().enumerate() {
            check(
                &mut c,
                i as u64 * 1000,
                DOWN.with_gpio2(bits << 14),
                if i == 4 { &[Rotate(1)] } else { &[] },
            );
        }
        check(&mut c, 10_000, DOWN, &[]);
        assert_eq!(c.next_alarm_us(10_000, Wake::Edges, None), None);
        check(&mut c, 600_000, DOWN, &[]);
        check(&mut c, 700_000, UP, &[]);
        check(&mut c, 710_000, UP, &[]);
    }

    #[test]
    fn independent_keys_deliver_simultaneous_releases_once() {
        let mut c = Controls::default();
        let all = Inputs {
            previous: true,
            next: true,
            play: true,
            ..DOWN
        };
        check(&mut c, 0, all, &[]);
        check(&mut c, 10_000, all, &[]);
        check(&mut c, 20_000, UP, &[]);
        check(&mut c, 30_000, UP, &[Select, Previous, Next, Play]);
        check(&mut c, 40_000, UP, &[]);
    }

    #[test]
    fn sleep_until_first_required_alarm_and_back_only_once() {
        let mut c = Controls::default();
        assert_eq!(c.next_alarm_us(0, Wake::Edges, None), None);
        assert_eq!(c.next_alarm_us(0, Wake::Poll, None), Some(400));
        assert_eq!(c.next_alarm_us(0, Wake::Poll, Some(250)), Some(250));
        check(&mut c, 100, DOWN, &[]);
        check(&mut c, 900, UP, &[]);
        check(&mut c, 1000, DOWN, &[]);
        assert_eq!(c.next_alarm_us(1000, Wake::Edges, None), Some(11_000));
        check(&mut c, 11_000, DOWN, &[]);
        assert_eq!(
            c.next_alarm_us(11_000, Wake::Edges, Some(600_000)),
            Some(551_000)
        );
        check(&mut c, 551_000, DOWN, &[Back]);
        assert_eq!(c.next_alarm_us(551_000, Wake::Edges, None), None);
        check(&mut c, 900_000, DOWN, &[]);
        check(&mut c, 910_000, UP, &[]);
        check(&mut c, 920_000, UP, &[]);
    }

    #[test]
    fn hold_wakes_without_leaving_the_timeout_editor() {
        let mut ui = crate::test_ui::timeout_editor();
        ui.tick(15_000);
        assert_eq!(ui.next_change_ms(), None);
        let mut c = Controls::default();
        for (ms, input) in [(0, DOWN), (10, DOWN), (550, DOWN), (600, UP), (610, UP)] {
            c.sample(ms * 1000, input, |event| ui.input(event));
        }
        assert_eq!(ui.next_change_ms(), Some(15_000));
        ui.input(Rotate(1));
        if crate::test_ui::grouped_menu() {
            ui.input(Select);
        }
        assert_eq!(ui.next_change_ms(), Some(30_000));
    }

    #[test]
    fn navigate_real_ui_and_wake_without_selecting() {
        let mut c = Controls::default();
        let mut ui = crate::test_ui::sine_tone_card();
        let grouped = crate::test_ui::grouped_menu();
        let mut now = 0;
        let mut sample = |ui: &mut Ui, input, ms| {
            now += ms * 1000;
            ui.tick(ms as u32);
            c.sample(now, input, |event| ui.input(event));
        };
        let click = |ui: &mut Ui, sample: &mut dyn FnMut(&mut Ui, Inputs, u64)| {
            for input in [DOWN, DOWN, UP, UP] {
                sample(ui, input, 10);
            }
        };
        click(&mut ui, &mut sample);
        for bits in [2, 3, 1, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        assert_eq!(ui.hz(), 441);
        for _ in 0..if grouped { 2 } else { 1 } {
            for (input, ms) in [(DOWN, 1), (DOWN, 10), (DOWN, 540), (UP, 1), (UP, 10)] {
                sample(&mut ui, input, ms);
            }
        }
        // From Home, two detents left to Screen Timeout or Settings.
        for bits in [1, 3, 2, 0, 1, 3, 2, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        click(&mut ui, &mut sample);
        if grouped {
            click(&mut ui, &mut sample);
        }
        for bits in [2, 3, 1, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        if grouped {
            click(&mut ui, &mut sample); // Save 15 seconds.
            click(&mut ui, &mut sample); // Reopen the editor before sleep.
        }
        assert_eq!(ui.next_change_ms(), Some(15_000));
        sample(&mut ui, UP, 15_000);
        assert_eq!(ui.next_change_ms(), None);
        click(&mut ui, &mut sample);
        assert_eq!(ui.next_change_ms(), Some(15_000));
        for bits in [2, 3, 1, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        if grouped {
            click(&mut ui, &mut sample);
        }
        assert_eq!(ui.next_change_ms(), Some(30_000));
    }
}
