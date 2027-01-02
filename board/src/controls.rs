//! Offline Echo Nano controls. See docs/firmware/controls.md for wiring evidence and assumptions.

use opendac::ui::Event;

/// Normalize only board controls for a wheel mounted on the right. USB
/// events already carry logical directions and never pass through here.
pub fn orient_event(event: Event, wheel_right: bool) -> Event {
    if !wheel_right {
        return event;
    }
    match event {
        Event::Rotate(steps) => Event::Rotate(steps.saturating_neg()),
        Event::Previous => Event::Next,
        Event::Next => Event::Previous,
        _ => event,
    }
}

/// Target interval for polling when GPIO edges are not captured.
pub const POLL_INTERVAL_US: u64 = 400;

const DEBOUNCE_US: u64 = 10_000;
const HOLD_US: u64 = 550_000;
const PREVIEW_US: u64 = 220_000;
const STEP_US: u64 = (HOLD_US - PREVIEW_US) / 10;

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
    preview: u8,
    keys: [Button; 2],
    play: Button,
    play_pressed: Option<u64>,
}

impl Controls {
    /// Decode two quadrature edges per detent instead of the default four.
    pub fn two_edges_per_detent() -> Self {
        let mut controls = Self::default();
        controls.encoder.half_step = true;
        controls
    }

    /// Discard incomplete travel on a change of wheel function. Keep the
    /// sampled phase so the next detent still takes exactly two edges on Nano.
    pub fn discard_partial_turn(&mut self) {
        self.encoder.steps = 0;
    }

    /// Sample quadrature independently of the button timers.
    pub fn sample_turn(&mut self, input: Inputs) -> Option<Event> {
        let turn = self.encoder.turn(input.a, input.b);
        if !self.wheel.down && !input.wheel {
            self.dragged = false;
        }
        if turn.is_some() {
            self.dragged |= self.wheel.down || input.wheel;
        }
        turn
    }

    /// Rebase after capture overflow, whose lost phases have unknown direction.
    pub fn rebase_turn(&mut self, input: Inputs) {
        self.encoder.last = None;
        self.discard_partial_turn();
        self.encoder.turn(input.a, input.b);
    }

    /// Call on each capture and timer expiry. Deliver simultaneous events in order.
    pub fn sample(&mut self, now_us: u64, input: Inputs, mut emit: impl FnMut(Event)) {
        if let Some(event) = self.sample_turn(input) {
            emit(event);
        }

        if let Some(at) = self.wheel.edge(now_us, input.wheel) {
            if self.wheel.down {
                self.pressed = Some(at);
                self.preview = 0;
                emit(Event::WheelPress);
            } else {
                if let Some(start) = self.pressed.take()
                    && !self.dragged
                {
                    // Classify at release onset, excluding release debounce time.
                    emit(if at - start >= HOLD_US {
                        Event::WheelHold
                    } else {
                        Event::WheelClick
                    });
                }
                self.dragged = false;
                emit(Event::WheelRelease);
            }
        }
        if let Some(start) = self.held_start() {
            let elapsed = now_us - start;
            if elapsed >= HOLD_US {
                self.pressed = None;
                emit(Event::WheelHold);
            } else if elapsed >= self.preview_offset() {
                self.preview = ((elapsed - PREVIEW_US) as u32 / STEP_US as u32) as u8 + 1;
                emit(Event::WheelPreview(self.preview));
            }
        }

        let keys = [(input.previous, Event::Previous), (input.next, Event::Next)];
        for (key, (raw, event)) in self.keys.iter_mut().zip(keys) {
            if key.edge(now_us, raw).is_some() && !key.down {
                emit(event);
            }
        }

        if let Some(at) = self.play.edge(now_us, input.play) {
            if self.play.down {
                self.play_pressed = Some(at);
            } else if let Some(start) = self.play_pressed.take() {
                emit(if at - start >= HOLD_US {
                    Event::Stop
                } else {
                    Event::Play
                });
            }
        }
        if input.play
            && self
                .play_pressed
                .is_some_and(|start| now_us - start >= HOLD_US)
        {
            self.play_pressed = None;
            emit(Event::Stop);
        }
    }

    fn held_start(&self) -> Option<u64> {
        self.pressed.filter(|_| self.wheel.raw && !self.dragged)
    }

    fn preview_offset(&self) -> u64 {
        PREVIEW_US + u64::from(self.preview) * STEP_US
    }

    /// Earliest absolute timer alarm after sampling at `now_us`, including the
    /// caller's earliest UI/audio deadline. None permits waiting for edges alone.
    pub fn next_alarm_us(&self, now_us: u64, wake: Wake, other_us: Option<u64>) -> Option<u64> {
        let poll = matches!(wake, Wake::Poll).then(|| now_us.saturating_add(POLL_INTERVAL_US));
        self.keys
            .iter()
            .filter_map(Button::deadline)
            .chain(self.wheel.deadline())
            .chain(self.play.deadline())
            .chain(
                self.play_pressed
                    .filter(|_| self.play.raw)
                    .map(|start| start.saturating_add(HOLD_US)),
            )
            .chain(
                self.held_start()
                    .map(|start| start.saturating_add(self.preview_offset())),
            )
            .chain(poll)
            .chain(other_us)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_orientation_changes_directions_only() {
        for event in [
            Event::Rotate(1),
            Event::Rotate(-2),
            Event::Previous,
            Event::Next,
            Event::Play,
        ] {
            assert_eq!(orient_event(event, false), event);
        }
        assert_eq!(orient_event(Event::Rotate(2), true), Event::Rotate(-2));
        assert_eq!(orient_event(Event::Previous, true), Event::Next);
        assert_eq!(orient_event(Event::Next, true), Event::Previous);
        assert_eq!(orient_event(Event::Play, true), Event::Play);
        assert_eq!(
            orient_event(Event::Rotate(i32::MIN), true),
            Event::Rotate(i32::MAX)
        );
    }
    use Event::*;
    use opendac::ui::Ui;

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
    fn partial_volume_turn_does_not_cancel_the_first_menu_detent() {
        let mut c = Controls::two_edges_per_detent();
        check(&mut c, 0, UP, &[]);
        check(&mut c, 1000, UP.with_gpio2(1 << 14), &[]);
        c.discard_partial_turn();
        check(&mut c, 2000, UP, &[]);
        check(&mut c, 3000, UP.with_gpio2(2 << 14), &[Rotate(1)]);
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
            check(
                &mut c,
                ms * 1000,
                input,
                if ms == 36 { &[WheelPress] } else { &[] },
            );
        }
        check(&mut c, 60_000, UP, &[WheelClick, WheelRelease]);
        check(&mut c, 800_000, UP, &[]);
    }

    #[test]
    fn release_before_or_at_threshold_even_when_timer_is_late() {
        for (release, event) in [
            (219_000, WheelClick),
            (220_000, WheelClick),
            (549_000, WheelClick),
            (549_999, WheelClick),
            (550_000, WheelHold),
            (551_000, WheelHold),
            (800_000, WheelHold),
        ] {
            let mut c = Controls::default();
            check(&mut c, 0, DOWN, &[]);
            check(&mut c, 10_000, DOWN, &[WheelPress]);
            check(&mut c, 219_000, DOWN, &[]);
            if release > 220_000 {
                check(&mut c, 220_000, DOWN, &[WheelPreview(1)]);
                check(&mut c, 253_000, DOWN, &[WheelPreview(2)]);
                check(&mut c, 286_000, DOWN, &[WheelPreview(3)]);
                check(&mut c, 319_000, DOWN, &[WheelPreview(4)]);
            }
            check(&mut c, release, UP, &[]);
            assert_eq!(
                c.next_alarm_us(release, Wake::Edges, None),
                Some(release + 10_000)
            );
            check(&mut c, release + 10_000, UP, &[event, WheelRelease]);
            check(&mut c, release + 30_000, UP, &[]);
        }
    }

    #[test]
    fn turning_clears_a_started_preview_and_consumes_release() {
        let mut c = Controls::two_edges_per_detent();
        check(&mut c, 0, DOWN, &[]);
        check(&mut c, 10_000, DOWN, &[WheelPress]);
        check(&mut c, 220_000, DOWN, &[WheelPreview(1)]);
        check(&mut c, 225_000, DOWN.with_gpio2(2 << 14), &[]);
        check(&mut c, 226_000, DOWN.with_gpio2(3 << 14), &[Rotate(1)]);
        check(&mut c, 550_000, DOWN.with_gpio2(3 << 14), &[]);
        check(&mut c, 600_000, UP.with_gpio2(3 << 14), &[]);
        check(&mut c, 610_000, UP.with_gpio2(3 << 14), &[WheelRelease]);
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
        check(&mut c, 10_000, DOWN, &[WheelPress]);
        assert_eq!(c.next_alarm_us(10_000, Wake::Edges, None), None);
        check(&mut c, 600_000, DOWN, &[]);
        check(&mut c, 700_000, UP, &[]);
        check(&mut c, 710_000, UP, &[WheelRelease]);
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
        check(&mut c, 10_000, all, &[WheelPress]);
        check(&mut c, 20_000, UP, &[]);
        check(
            &mut c,
            30_000,
            UP,
            &[WheelClick, WheelRelease, Previous, Next, Play],
        );
        check(&mut c, 40_000, UP, &[]);
    }

    #[test]
    fn play_hold_fires_once_and_a_release_before_the_deadline_still_taps() {
        let play = Inputs { play: true, ..UP };
        let mut c = Controls::default();
        check(&mut c, 0, play, &[]);
        check(&mut c, 10_000, play, &[]);
        assert_eq!(c.next_alarm_us(10_000, Wake::Edges, None), Some(HOLD_US));
        check(&mut c, HOLD_US - 1, UP, &[]);
        check(&mut c, HOLD_US + 9_999, UP, &[Play]);
        let start = 600_000;
        check(&mut c, start, play, &[]);
        check(&mut c, start + DEBOUNCE_US, play, &[]);
        check(&mut c, start + HOLD_US - 1, play, &[]);
        check(&mut c, start + HOLD_US, play, &[Stop]);
        check(&mut c, 1_200_000, play, &[]);
        check(&mut c, 1_300_000, UP, &[]);
        check(&mut c, 1_310_000, UP, &[]);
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
        check(&mut c, 11_000, DOWN, &[WheelPress]);
        assert_eq!(
            c.next_alarm_us(11_000, Wake::Edges, Some(600_000)),
            Some(221_000)
        );
        for step in 1..=10 {
            let at = 1000 + PREVIEW_US + u64::from(step - 1) * STEP_US;
            assert_eq!(c.next_alarm_us(at - 1, Wake::Edges, None), Some(at));
            check(&mut c, at, DOWN, &[WheelPreview(step)]);
        }
        assert_eq!(c.next_alarm_us(550_999, Wake::Edges, None), Some(551_000));
        check(&mut c, 550_999, DOWN, &[]);
        check(&mut c, 551_000, DOWN, &[WheelHold]);
        assert_eq!(c.next_alarm_us(551_000, Wake::Edges, None), None);
        check(&mut c, 900_000, DOWN, &[]);
        check(&mut c, 910_000, UP, &[]);
        check(&mut c, 920_000, UP, &[WheelRelease]);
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
        ui.input(Select);
        assert_eq!(ui.next_change_ms(), Some(30_000));
    }

    #[test]
    fn navigate_real_ui_and_wake_without_selecting() {
        let mut c = Controls::default();
        let mut ui = crate::test_ui::sine_tone_card();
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
        for _ in 0..2 {
            for (input, ms) in [(DOWN, 1), (DOWN, 10), (DOWN, 540), (UP, 1), (UP, 10)] {
                sample(&mut ui, input, ms);
            }
        }
        // From Tools on Home, one detent right to Settings.
        for bits in [2, 3, 1, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        click(&mut ui, &mut sample);
        click(&mut ui, &mut sample);
        for bits in [2, 3, 1, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        click(&mut ui, &mut sample); // Save 15 seconds.
        click(&mut ui, &mut sample); // Reopen the editor before sleep.
        assert_eq!(ui.next_change_ms(), Some(15_000));
        sample(&mut ui, UP, 15_000);
        assert_eq!(ui.next_change_ms(), None);
        click(&mut ui, &mut sample);
        assert_eq!(ui.next_change_ms(), Some(14_980));
        for bits in [2, 3, 1, 0] {
            sample(&mut ui, UP.with_gpio2(bits << 14), 1);
        }
        click(&mut ui, &mut sample);
        assert_eq!(ui.next_change_ms(), Some(30_000));
    }
}
