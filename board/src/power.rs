//! Offline player policy. All outputs are intentions, never register operations.
//! See docs/power.md for the limits of the stock battery and shutdown evidence.

use echolab::ui::{Event, Ui};

/// One observation per service pass. USB presence says nothing about charge status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Supply {
    Unknown,
    Usb,
    /// Synthetic channel 0. Supply a conversion only once, then None until fresh.
    Battery {
        fresh_adc: Option<u16>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Bright,
    Dim,
    Blank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Requested,
    Inactive,
    LowBattery,
}

/// Each step requires explicit success, including when already idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Stop production, drain queued audio, confirm mute and stop the stream.
    SilenceAudio,
    /// Finish outstanding transfers and confirm media is idle.
    FinishStorage,
    /// Complete the final display transfer.
    BlankDisplay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    Stopping(Reason, Step),
    /// End of the simulation. Neither loss of power nor safe charging is implied.
    Quiesced(Reason),
}

/// All timestamps use the controls clock, monotonic microseconds including sleep.
pub struct Power {
    state: State,
    dim_us: u64,
    inactivity_us: u64,
    last_input: u64,
    idle_since: Option<u64>,
    low_samples: u8,
}

impl Power {
    /// Zero disables the corresponding timer. UI screen timeout is independent.
    pub fn new(now_us: u64, dim_after_ms: u32, shutdown_after_ms: u32) -> Self {
        Self {
            state: State::Running,
            dim_us: u64::from(dim_after_ms) * 1000,
            inactivity_us: u64::from(shutdown_after_ms) * 1000,
            last_input: now_us,
            idle_since: None,
            low_samples: 0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// After Ui::tick, forward each decoded event here before update. The UI
    /// itself consumes the first wake event. Return true if a redraw is needed.
    pub fn input(&mut self, now_us: u64, ui: &mut Ui, event: Event) -> bool {
        if self.state != State::Running || event == Event::Rotate(0) {
            return false;
        }
        self.last_input = now_us;
        self.idle_since = None;
        ui.input(event);
        true
    }

    /// Feed once at startup, then after input, alarms and changes of service
    /// state. Busy includes playing, draining, exporting and active storage.
    pub fn update(&mut self, now_us: u64, supply: Supply, busy: bool) {
        if self.state != State::Running {
            return;
        }
        let Supply::Battery { fresh_adc } = supply else {
            self.low_samples = 0;
            self.idle_since = None;
            return;
        };

        // Offline approximation of M0+13f98 / +1400a, not a calibrated cutoff.
        if let Some(raw) = fresh_adc {
            if raw < 1024 && ((u32::from(raw) * 5000) >> 10) < 3450 {
                self.low_samples += 1;
            } else {
                self.low_samples = 0;
            }
        }
        if self.low_samples > 20 {
            self.begin(Reason::LowBattery);
        } else if busy {
            self.idle_since = None;
        } else {
            let start = *self.idle_since.get_or_insert(now_us);
            if self.inactivity_us != 0 && now_us - start >= self.inactivity_us {
                self.begin(Reason::Inactive);
            }
        }
    }

    /// A separate confirmed command. Back, a held boot key and wake never call this.
    pub fn request_shutdown(&mut self) {
        self.begin(Reason::Requested);
    }

    fn begin(&mut self, reason: Reason) {
        if self.state == State::Running {
            self.state = State::Stopping(reason, Step::SilenceAudio);
        }
    }

    /// Acknowledge only a successful completion. On failure retain the pending
    /// step. Stale or out-of-order acknowledgements return false.
    pub fn complete(&mut self, step: Step) -> bool {
        let State::Stopping(reason, pending) = self.state else {
            return false;
        };
        if pending != step {
            return false;
        }
        self.state = match step {
            Step::SilenceAudio => State::Stopping(reason, Step::FinishStorage),
            Step::FinishStorage => State::Stopping(reason, Step::BlankDisplay),
            Step::BlankDisplay => State::Quiesced(reason),
        };
        true
    }

    pub fn display(&self, now_us: u64, ui: &Ui) -> Display {
        if ui.asleep()
            || matches!(
                self.state,
                State::Stopping(_, Step::BlankDisplay) | State::Quiesced(_)
            )
        {
            Display::Blank
        } else if self.dim_us != 0 && now_us - self.last_input >= self.dim_us {
            Display::Dim
        } else {
            Display::Bright
        }
    }

    /// Absolute deadline after update. Merge with independent service deadlines
    /// and pass to Controls::next_alarm_us. Stopping steps need their own service.
    pub fn next_alarm_us(&self, now_us: u64, ui: &Ui) -> Option<u64> {
        if self.state != State::Running {
            return None;
        }
        let dim = (self.dim_us != 0 && self.display(now_us, ui) == Display::Bright)
            .then(|| self.last_input.saturating_add(self.dim_us));
        let shutdown = self
            .idle_since
            .filter(|_| self.inactivity_us != 0)
            .map(|start| start.saturating_add(self.inactivity_us));
        let visible = ui
            .next_change_ms()
            .map(|ms| (now_us / 1000 + u64::from(ms)).saturating_mul(1000));
        dim.into_iter().chain(shutdown).chain(visible).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{Controls, Inputs, Wake};
    use Step::*;

    const BATTERY: Supply = Supply::Battery { fresh_adc: None };

    fn screen_timeout() -> Ui {
        let mut ui = Ui::default();
        for event in [Event::Rotate(-1), Event::Select, Event::Rotate(1)] {
            ui.input(event);
        }
        ui
    }

    #[test]
    fn dim_does_not_swallow_input_or_stop_playback() {
        let mut ui = Ui::default();
        ui.input(Event::Rotate(1)); // Music to Sine Tone.
        let mut power = Power::new(321, 1000, 2000);
        power.update(321, BATTERY, true);
        assert_eq!(power.next_alarm_us(321, &ui), Some(1_000_321));
        assert_eq!(power.display(1_000_320, &ui), Display::Bright);
        assert_eq!(power.display(1_000_321, &ui), Display::Dim);
        assert_eq!(power.next_alarm_us(1_000_321, &ui), None);
        power.update(3_000_000, BATTERY, true);
        assert!(!power.input(3_000_000, &mut ui, Event::Rotate(0)));
        assert_eq!(power.display(3_000_000, &ui), Display::Dim);
        assert!(power.input(3_000_000, &mut ui, Event::Play));
        assert!(ui.take_play().is_some());
        assert_eq!(power.display(3_000_000, &ui), Display::Bright);
    }

    #[test]
    fn ui_owns_blanking_and_consumes_exactly_one_wake_event() {
        let mut ui = screen_timeout();
        let mut power = Power::new(0, 20_000, 0);
        let mut controls = Controls::default();
        power.update(400, BATTERY, false);
        let alarm = power.next_alarm_us(400, &ui);
        assert_eq!(alarm, Some(15_000_000));
        assert_eq!(controls.next_alarm_us(400, Wake::Poll, alarm), Some(800));
        assert_eq!(controls.next_alarm_us(400, Wake::Edges, alarm), alarm);
        ui.tick(15_000);
        assert_eq!(power.display(15_000_000, &ui), Display::Blank);
        assert_eq!(power.next_alarm_us(15_000_000, &ui), None);
        let mut events = 0;
        for (now, down) in [
            (15_000_000, true),
            (15_010_000, true),
            (15_550_000, true),
            (15_560_000, false),
            (15_570_000, false),
        ] {
            controls.sample(
                now,
                Inputs {
                    wheel: down,
                    ..Inputs::default()
                },
                |event| {
                    events += 1;
                    assert_eq!(event, Event::Back);
                    assert!(power.input(now, &mut ui, event));
                },
            );
            power.update(now, BATTERY, false);
        }
        assert_eq!(events, 1);
        assert_eq!(power.display(15_570_000, &ui), Display::Bright);
        // Still in the timeout editor. One step restores timeout off.
        assert!(power.input(15_570_000, &mut ui, Event::Rotate(-1)));
        assert_eq!(ui.next_change_ms(), None);
    }

    #[test]
    fn blanking_preserves_inactivity_deadline_and_earlier_feedback() {
        let mut ui = screen_timeout();
        let mut power = Power::new(0, 10_000, 30_000);
        ui.export_result(true);
        power.update(0, BATTERY, false);
        assert_eq!(power.next_alarm_us(400, &ui), Some(1_800_000));
        ui.tick(1800);
        assert_eq!(power.next_alarm_us(1_800_400, &ui), Some(10_000_000));
        ui.tick(8200);
        assert_eq!(power.display(10_000_000, &ui), Display::Dim);
        assert_eq!(power.next_alarm_us(10_000_000, &ui), Some(15_000_000));
        ui.tick(5000);
        assert_eq!(power.display(15_000_000, &ui), Display::Blank);
        assert_eq!(power.next_alarm_us(15_000_000, &ui), Some(30_000_000));
        power.update(30_000_000, BATTERY, false);
        assert_eq!(
            power.state(),
            State::Stopping(Reason::Inactive, SilenceAudio)
        );
    }

    #[test]
    fn inactivity_requires_uninterrupted_idle_on_battery() {
        let mut power = Power::new(0, 0, 1000);
        let mut ui = Ui::default();
        power.update(0, BATTERY, false);
        for (now, supply, busy) in [
            (999_999, BATTERY, true),
            (9_000_000, Supply::Usb, false),
            (15_000_000, Supply::Unknown, false),
        ] {
            power.update(now, supply, busy);
            assert_eq!(power.state(), State::Running);
            assert_eq!(power.next_alarm_us(now, &ui), None);
        }
        power.update(20_000_000, BATTERY, false);
        assert_eq!(power.next_alarm_us(20_000_000, &ui), Some(21_000_000));
        power.input(21_000_000, &mut ui, Event::Back);
        power.update(21_000_000, BATTERY, false);
        power.update(21_999_999, BATTERY, false);
        assert_eq!(power.state(), State::Running);
        power.update(22_000_000, BATTERY, false);
        assert_eq!(
            power.state(),
            State::Stopping(Reason::Inactive, SilenceAudio)
        );
    }

    #[test]
    fn low_battery_needs_fresh_samples_but_preempts_busy() {
        let mut power = Power::new(0, 0, 0);
        let sample = |raw| Supply::Battery {
            fresh_adc: Some(raw),
        };
        let mut now = 0;
        for reset in [sample(707), sample(1024), Supply::Usb, Supply::Unknown] {
            for _ in 0..20 {
                now += 1;
                power.update(now, sample(706), true);
                power.update(now, BATTERY, true);
            }
            power.update(now, reset, true);
            assert_eq!(power.state(), State::Running);
        }
        for _ in 0..21 {
            now += 1;
            power.update(now, sample(706), true);
        }
        assert_eq!(
            power.state(),
            State::Stopping(Reason::LowBattery, SilenceAudio)
        );
    }

    #[test]
    fn shutdown_waits_for_each_success_and_never_reopens_input() {
        let mut power = Power::new(0, 0, 0);
        let mut ui = Ui::default();
        assert!(!power.complete(SilenceAudio));
        power.request_shutdown();
        for step in [SilenceAudio, FinishStorage, BlankDisplay] {
            power.request_shutdown();
            power.update(1_000_000_000, Supply::Usb, false);
            assert!(!power.input(1_000_000_000, &mut ui, Event::Play));
            assert_eq!(power.next_alarm_us(1_000_000_000, &ui), None);
            for wrong in [SilenceAudio, FinishStorage, BlankDisplay] {
                if wrong != step {
                    assert!(!power.complete(wrong));
                }
            }
            assert_eq!(power.state(), State::Stopping(Reason::Requested, step));
            assert!(power.complete(step));
            assert!(!power.complete(step));
        }
        power.request_shutdown();
        assert!(!power.input(1_000_000_000, &mut ui, Event::Play));
        assert!(ui.take_play().is_none());
        assert_eq!(power.display(1_000_000_000, &ui), Display::Blank);
        assert_eq!(power.state(), State::Quiesced(Reason::Requested));
    }
}
