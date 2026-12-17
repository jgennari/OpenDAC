//! Wheel controls and OLED screen for a scope-only bench.
//!
//! The caller owns scope authorization and the guarded backend. Dispatch each
//! returned request once, in order, and report the resulting status with
//! `update_status`. Feed subsequent backend status updates while a run is
//! active, and elapsed time to expire an unused arm.

use super::{
    Case, Plan, Route, Wave,
    wire::{Request, State, Status},
};
use crate::ui::{Event, Framebuffer, NOTES, nearest_note, offset_index};

const ARM_MS: u32 = 5_000;
const BURST_MS: u16 = 500;
const ROUTES: [Route; 4] = [Route::Stereo, Route::Left, Route::Right, Route::Anti];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Frequency,
    Level,
    Route,
    Waveform,
    Pitch,
    #[cfg(any(feature = "bench-test", test))]
    Test,
}

const FIELDS: &[Field] = &[
    Field::Frequency,
    Field::Level,
    Field::Route,
    Field::Waveform,
    Field::Pitch,
    #[cfg(any(feature = "bench-test", test))]
    Field::Test,
];
const WAVES: [Wave; 10] = [
    Wave::Silence,
    Wave::Sine,
    Wave::Square,
    Wave::Triangle,
    Wave::Saw,
    Wave::White,
    Wave::Pink,
    Wave::Brown,
    Wave::Linear,
    Wave::Log,
];
const NAMES: [&[u8]; 10] = [
    b"MUTE", b"SINE", b"SQUARE", b"TRI", b"SAW", b"WHITE", b"PINK", b"BROWN", b"LIN", b"LOG",
];

/// Edits one bounded burst. Each launch requires its own Select then Play.
pub struct Controller {
    case: Case,
    field: Field,
    scope_authorized: bool,
    arm_ms: u32,
    pending_run: bool,
    stopping: bool,
    status: Option<Status>,
    #[cfg(any(feature = "bench-test", test))]
    preview_ms: u32,
    #[cfg(any(feature = "bench-test", test))]
    paused: bool,
    suite: bool,
}

impl Default for Controller {
    fn default() -> Self {
        Self::new()
    }
}

impl Controller {
    pub const fn new() -> Self {
        Self {
            case: Case {
                ms: BURST_MS,
                ..Case::REFERENCE
            },
            field: Field::Frequency,
            scope_authorized: false,
            arm_ms: 0,
            pending_run: false,
            stopping: false,
            status: None,
            #[cfg(any(feature = "bench-test", test))]
            preview_ms: 0,
            #[cfg(any(feature = "bench-test", test))]
            paused: false,
            suite: false,
        }
    }

    /// A remote upload always invalidates local permission to start. Mirror
    /// single signals, retaining the shorter local burst limit on replay.
    pub fn observe_plan(&mut self, plan: &Plan) {
        self.arm_ms = 0;
        self.field = Field::Frequency;
        self.suite = plan.cases().len() > 1;
        if let [case] = plan.cases() {
            self.case = *case;
        }
    }

    /// Select a menu signal without granting authority or starting output.
    /// Keep the user's attenuation and enforce the short local duration.
    #[cfg(any(feature = "bench-test", test))]
    pub fn select_signal(&mut self, signal: crate::signal::Signal) -> bool {
        use crate::signal::Signal::*;
        if self.active() {
            return false;
        }
        let mut case = Case {
            ms: BURST_MS,
            attenuation: self.case.attenuation,
            ..Case::REFERENCE
        };
        match signal {
            Sine(hz) | Square(hz) | Triangle(hz) | Saw(hz) => {
                if !(20..=20_000).contains(&hz) {
                    return false;
                }
                case.hz = hz as u16;
                case.wave = match signal {
                    Square(_) => Wave::Square,
                    Triangle(_) => Wave::Triangle,
                    Saw(_) => Wave::Saw,
                    _ => Wave::Sine,
                };
            }
            White => case.wave = Wave::White,
            Pink => case.wave = Wave::Pink,
            Brown => case.wave = Wave::Brown,
            Linear => case.wave = Wave::Linear,
            Log => case.wave = Wave::Log,
            Left => case.route = Route::Left,
            Right => case.route = Route::Right,
            AntiPhase => case.route = Route::Anti,
            InPhase | BenchTest => {}
        }
        self.arm_ms = 0;
        self.suite = false;
        self.case = case;
        self.field = if signal == BenchTest {
            Field::Test
        } else {
            Field::Frequency
        };
        self.preview_ms = 0;
        self.paused = false;
        true
    }

    pub fn case(&self) -> Case {
        self.case
    }

    pub fn field(&self) -> Field {
        self.field
    }

    pub fn status(&self) -> Option<Status> {
        self.status
    }

    pub fn armed(&self) -> bool {
        self.arm_ms != 0
    }

    /// Supply the caller's current scope-only authorization. Dispatch a returned
    /// Stop when authorization is revoked during a run or while starting one.
    pub fn set_scope_authority(&mut self, authorized: bool) -> Option<Request> {
        if authorized == self.scope_authorized {
            return None;
        }
        self.scope_authorized = authorized;
        self.arm_ms = 0;
        if !authorized && self.active() {
            self.stopping = true;
            return Some(Request::Stop);
        }
        // Obtain current backend state before allowing a fresh arm.
        if authorized && !self.active() {
            self.status = None;
            return Some(Request::Status);
        }
        None
    }

    /// Apply an ordered backend response or current status observation.
    pub fn update_status(&mut self, status: Status) {
        if self.status != Some(status) {
            self.arm_ms = 0;
        }
        self.status = Some(status);
        self.pending_run = false;
        if status.state != State::Playing {
            self.stopping = false;
        }
    }

    /// Invalidate backend state after a communication failure. An outstanding
    /// or previously active run can still be stopped when its outcome is unknown.
    pub fn status_unavailable(&mut self) {
        self.arm_ms = 0;
        self.pending_run = self.active();
        self.status = None;
    }

    /// Returns true only when a timed display update is due.
    pub fn advance_ms(&mut self, elapsed_ms: u32) -> bool {
        #[cfg(any(feature = "bench-test", test))]
        if self.field == Field::Test && !self.paused {
            let old = self.preview_ms;
            self.preview_ms = old
                .saturating_add(elapsed_ms)
                .min(super::sequence::DURATION_MS);
            return old / 50 != self.preview_ms / 50;
        }
        let armed = self.armed();
        self.arm_ms = self.arm_ms.saturating_sub(elapsed_ms);
        armed != self.armed()
    }

    /// Previous/Next choose a field. The wheel edits it. Select arms one
    /// burst and Play starts or stops the burst. Back cancels the arm or stops.
    pub fn input(&mut self, event: Event) -> Option<Request> {
        match event {
            Event::Play | Event::Back if self.active() => {
                self.arm_ms = 0;
                self.stopping = true;
                Some(Request::Stop)
            }
            Event::Export => Some(Request::Status),
            _ if self.active() => None,
            #[cfg(any(feature = "bench-test", test))]
            Event::Play | Event::Select if self.field == Field::Test => {
                if self.preview_ms == super::sequence::DURATION_MS {
                    self.preview_ms = 0;
                    self.paused = false;
                } else {
                    self.paused = !self.paused;
                }
                None
            }
            Event::Back => {
                self.field = Field::Frequency;
                self.arm_ms = 0;
                None
            }
            Event::Select if self.armed() => {
                self.arm_ms = 0;
                None
            }
            Event::Select if self.scope_authorized => {
                if self.ready() {
                    self.case.ms = BURST_MS;
                    self.arm_ms = ARM_MS;
                    None
                } else {
                    Some(Request::Status)
                }
            }
            Event::Play if self.scope_authorized && self.armed() && self.ready() => {
                self.arm_ms = 0;
                let plan = Plan::new(&[self.case], 0)?;
                self.pending_run = true;
                self.suite = false;
                Some(Request::Run(plan))
            }
            Event::Previous | Event::Next => {
                self.arm_ms = 0;
                let len = FIELDS.len();
                let delta = if event == Event::Next { 1 } else { len - 1 };
                self.field = FIELDS[(self.field as usize + delta) % len];
                #[cfg(any(feature = "bench-test", test))]
                if self.field == Field::Test {
                    self.preview_ms = 0;
                    self.paused = false;
                }
                None
            }
            Event::Rotate(steps) if steps != 0 => {
                self.arm_ms = 0;
                self.adjust(steps);
                None
            }
            _ => None,
        }
    }

    pub fn active(&self) -> bool {
        self.pending_run
            || self
                .status
                .is_some_and(|status| matches!(status.state, State::Playing | State::Muted))
    }

    fn ready(&self) -> bool {
        self.status.is_some_and(|status| {
            matches!(status.state, State::Idle | State::Complete | State::Timed)
                && status.fault == 0
                && status.cleanup == 0
                && status.underruns == 0
        })
    }

    fn adjust(&mut self, steps: i32) {
        self.case.ms = BURST_MS;
        match self.field {
            Field::Pitch => {
                let index = nearest_note(self.case.hz.into());
                self.case.hz = NOTES[offset_index(index, steps, NOTES.len())] as u16;
                self.case.wave = Wave::Sine;
            }
            Field::Waveform => {
                let n = WAVES.len() as i32;
                self.case.wave =
                    WAVES[((self.case.wave as i32 + steps.rem_euclid(n)) % n) as usize];
            }
            #[cfg(any(feature = "bench-test", test))]
            Field::Test => {}
            Field::Frequency => {
                let hz = i32::from(self.case.hz);
                let step = match hz {
                    20..=99 => 1,
                    100..=999 => 10,
                    _ => 100,
                };
                self.case.hz = hz
                    .saturating_add(steps.saturating_mul(step))
                    .clamp(20, 20_000) as u16;
            }
            Field::Level => {
                // Clockwise increases output level by lowering the attenuation.
                self.case.attenuation = i32::from(self.case.attenuation)
                    .saturating_sub(steps)
                    .clamp(18, 60) as u8;
            }
            Field::Route => {
                let index = (self.case.route as i32 + steps.rem_euclid(4)).rem_euclid(4) as usize;
                self.case.route = ROUTES[index];
            }
        }
    }

    pub fn framebuffer(&self) -> Framebuffer {
        let mut frame = Framebuffer::default();
        self.render(&mut frame);
        frame
    }

    pub fn render(&self, frame: &mut Framebuffer) {
        *frame = Framebuffer::default();
        #[cfg(any(feature = "bench-test", test))]
        if self.field == Field::Test && !self.active() {
            super::sequence::render(frame, self.preview_ms);
            if self.paused {
                text(frame, 90, 19, b"PAUSE");
            }
            return;
        }
        let banner: &[u8] = if self.stopping {
            b"STOP REQUESTED"
        } else if self.status.is_some_and(|s| s.state == State::Muted) {
            b"MUTED / PLAY TO STOP"
        } else if self.active() {
            b"PLAY TO STOP"
        } else if !self.scope_authorized {
            b"SCOPE LOCKED"
        } else if self.armed() {
            b"ARMED / PRESS PLAY"
        } else if self.ready() {
            if self.status.is_some_and(|s| s.state == State::Timed) {
                b"TIMED / SELECT TO ARM"
            } else {
                b"SCOPE / SELECT TO ARM"
            }
        } else {
            match self.status.map(|status| status.state) {
                Some(State::Rejected) => b"REJECTED / SELECT",
                Some(_) => b"BENCH FAULT",
                None => b"SELECT FOR STATUS",
            }
        };
        text(frame, 2, 0, banner);
        if self.active() && self.suite {
            text(frame, 9, 12, b"LIVE SUITE");
            return;
        }
        let wave = self.case.wave as usize;
        if self.field == Field::Pitch {
            text(frame, 2, 8, b">PITCH");
            let x = number(frame, 40, 8, self.case.hz);
            text(frame, x, 8, b"HZ");
        } else if self.field == Field::Waveform {
            text(frame, 2, 8, b">");
            text(frame, 9, 8, b"WAVE");
            text(frame, 40, 8, NAMES[wave]);
        } else {
            text(frame, 2, 8 + self.field as usize * 8, b">");
            text(frame, 9, 8, NAMES[wave]);
            if (1..=4).contains(&wave) {
                let x = number(frame, 40, 8, self.case.hz);
                text(frame, x, 8, b"HZ");
            } else if wave >= 8 {
                text(frame, 40, 8, b"20-20K");
            }
        }
        text(frame, 9, 16, b"LEVEL");
        let x = text(frame, 40, 16, b"-");
        let x = number(frame, x, 16, self.case.attenuation.into());
        text(frame, x, 16, b" DB");
        text(frame, 9, 24, b"ROUTE");
        let route: &[u8] = match self.case.route {
            Route::Stereo => b"STEREO",
            Route::Left => b"LEFT",
            Route::Right => b"RIGHT",
            Route::Anti => b"ANTI",
        };
        text(frame, 40, 24, route);
        let x = number(frame, 90, 8, self.case.ms);
        text(frame, x, 8, b" MS");
        text(frame, 74, 16, b"PREV/NEXT");
        text(frame, 96, 24, b"WHEEL");
    }
}

pub(super) fn number(frame: &mut Framebuffer, x: usize, y: usize, mut value: u16) -> usize {
    let mut digits = [0; 5];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return text(frame, x, y, &digits[start..]);
        }
    }
}

pub(super) fn text(frame: &mut Framebuffer, x: usize, y: usize, label: &[u8]) -> usize {
    frame.text(x, y, label, 1, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Status = Status {
        state: State::Idle,
        frames: 0,
        fault: 0,
        cleanup: 0,
        underruns: 0,
        run_id: 0,
    };

    fn ready() -> Controller {
        let mut controller = Controller::new();
        assert_eq!(controller.set_scope_authority(true), Some(Request::Status));
        controller.update_status(IDLE);
        controller
    }

    #[test]
    fn selecting_a_tool_cancels_arm_and_cannot_replace_an_active_run() {
        use crate::signal::Signal;
        let mut controller = ready();
        controller.input(Event::Select);
        assert!(controller.armed());
        assert!(controller.select_signal(Signal::Triangle(1379)));
        assert!(!controller.armed());
        assert_eq!(controller.case().wave, Wave::Triangle);
        assert_eq!(controller.case().hz, 1379);
        assert_eq!(controller.case().ms, BURST_MS);
        assert_eq!(controller.input(Event::Play), None);
        assert!(!controller.select_signal(Signal::Square(u32::MAX)));
        controller.input(Event::Select);
        assert!(matches!(
            controller.input(Event::Play),
            Some(Request::Run(_))
        ));
        assert!(!controller.select_signal(Signal::Pink));
        assert_eq!(controller.input(Event::Back), Some(Request::Stop));
    }

    #[test]
    fn authorization_and_a_fresh_arm_are_required_for_every_burst() {
        let mut controller = Controller::new();
        controller.update_status(IDLE);
        assert_eq!(controller.input(Event::Select), None);
        assert!(!controller.armed());
        assert_eq!(controller.input(Event::Play), None);

        assert_eq!(controller.set_scope_authority(true), Some(Request::Status));
        assert_eq!(controller.input(Event::Select), Some(Request::Status));
        assert_eq!(controller.input(Event::Play), None);
        controller.update_status(IDLE);
        assert_eq!(controller.input(Event::Select), None);
        assert!(controller.armed());
        let Some(Request::Run(plan)) = controller.input(Event::Play) else {
            panic!("armed Play should request a run");
        };
        assert!(!controller.armed());
        assert_eq!(plan.cases(), &[controller.case()]);
        assert_eq!(plan.frames(), 24_000);
        assert_eq!(plan.gap_ms(), 0);

        controller.update_status(Status {
            state: State::Complete,
            frames: plan.frames(),
            run_id: 1,
            ..IDLE
        });
        assert_eq!(controller.input(Event::Play), None);
        controller.input(Event::Select);
        assert!(matches!(
            controller.input(Event::Play),
            Some(Request::Run(_))
        ));
    }

    #[test]
    fn edits_navigation_expiry_and_backend_changes_disarm() {
        for event in [
            Event::Rotate(1),
            Event::Previous,
            Event::Next,
            Event::Back,
            Event::Select,
        ] {
            let mut controller = ready();
            controller.input(Event::Select);
            controller.input(event);
            assert!(!controller.armed());
            assert_eq!(controller.input(Event::Play), None);
        }

        let mut controller = ready();
        controller.input(Event::Select);
        controller.advance_ms(ARM_MS - 1);
        controller.update_status(IDLE);
        assert!(controller.armed());
        controller.advance_ms(1);
        assert!(!controller.armed());
        controller.input(Event::Select);
        controller.update_status(Status { run_id: 1, ..IDLE });
        assert!(!controller.armed());
        controller.input(Event::Select);
        controller.set_scope_authority(false);
        assert!(!controller.armed());
        assert_eq!(controller.input(Event::Play), None);
    }

    #[test]
    fn stop_works_pending_playing_and_after_lost_status() {
        let mut controller = ready();
        controller.input(Event::Select);
        assert!(matches!(
            controller.input(Event::Play),
            Some(Request::Run(_))
        ));
        controller.status_unavailable();
        assert_eq!(controller.input(Event::Back), Some(Request::Stop));
        controller.update_status(Status {
            state: State::Playing,
            run_id: 1,
            ..IDLE
        });
        assert_eq!(controller.input(Event::Play), Some(Request::Stop));
        assert_eq!(controller.set_scope_authority(false), Some(Request::Stop));
        controller.update_status(Status {
            state: State::Complete,
            run_id: 1,
            ..IDLE
        });
        assert_eq!(controller.input(Event::Back), None);
        assert_eq!(controller.input(Event::Play), None);
    }

    #[test]
    fn fault_rejection_underrun_and_cleanup_error_block_arm() {
        let mut controller = ready();
        for status in [
            Status {
                state: State::Fault,
                ..IDLE
            },
            Status {
                state: State::Rejected,
                ..IDLE
            },
            Status { fault: 1, ..IDLE },
            Status { cleanup: 1, ..IDLE },
            Status {
                underruns: 1,
                ..IDLE
            },
        ] {
            controller.update_status(status);
            assert_eq!(controller.input(Event::Select), Some(Request::Status));
            assert!(!controller.armed());
            assert_eq!(controller.input(Event::Play), None);
        }
    }

    #[test]
    fn wheel_extremes_keep_settings_inside_the_plan_limits() {
        let mut controller = Controller::new();
        controller.input(Event::Rotate(i32::MAX));
        assert_eq!(controller.case().hz, 20_000);
        controller.input(Event::Rotate(i32::MIN));
        assert_eq!(controller.case().hz, 20);
        controller.input(Event::Next);
        assert_eq!(controller.field(), Field::Level);
        controller.input(Event::Rotate(i32::MAX));
        assert_eq!(controller.case().attenuation, 18);
        controller.input(Event::Rotate(i32::MIN));
        assert_eq!(controller.case().attenuation, 60);
        controller.input(Event::Next);
        assert_eq!(controller.field(), Field::Route);
        controller.input(Event::Rotate(i32::MAX));
        assert_eq!(controller.case().route, Route::Anti);
        controller.input(Event::Rotate(1));
        assert_eq!(controller.case().route, Route::Stereo);
        controller.input(Event::Rotate(-2));
        assert_eq!(controller.case().route, Route::Right);
        assert!(controller.case().valid());
    }

    #[test]
    fn pitch_selects_a_bounded_sine_from_the_shared_note_table() {
        let mut c = ready();
        for _ in 0..4 {
            c.input(Event::Next);
        }
        assert_eq!(c.field(), Field::Pitch);
        c.input(Event::Rotate(i32::MIN));
        c.input(Event::Rotate(48));
        assert_eq!(c.case().hz, 440);
        assert_eq!(c.case().wave, Wave::Sine);
        c.input(Event::Rotate(i32::MAX));
        assert_eq!(c.case().hz, 4186);
    }

    #[test]
    fn framebuffer_marks_the_active_field_and_arm() {
        let mut controller = ready();
        let initial = controller.framebuffer();
        for row in 0..4 {
            assert!((row * 8..row * 8 + 7).any(|y| (0..128).any(|x| initial.pixel(x, y))));
        }
        assert!(initial.pixel(2, 8));
        assert!(!initial.pixel(2, 16));
        controller.input(Event::Next);
        let level = controller.framebuffer();
        assert!(!level.pixel(2, 8));
        assert!(level.pixel(2, 16));
        controller.input(Event::Select);
        assert_ne!(controller.framebuffer(), level);
    }
}
