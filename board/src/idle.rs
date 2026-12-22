//! Offline idle planning for a service loop. See docs/firmware/idle.md for the wait contract.

use opendac::ui::Ui;

use crate::{
    controls::{Controls, Wake},
    power::Power,
};

/// Absolute service deadlines in the same monotonic microseconds as Controls.
/// Use None for an inactive service. Keep each deadline until its owner services it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Deadlines {
    pub audio_us: Option<u64>,
    pub media_us: Option<u64>,
    pub battery_us: Option<u64>,
    pub watchdog_us: Option<u64>,
}

impl Deadlines {
    fn earliest(self) -> Option<u64> {
        [
            self.audio_us,
            self.media_us,
            self.battery_us,
            self.watchdog_us,
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// Capabilities established for the intended wait state. The default uses polling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WakeSupport {
    /// Input wakes the loop within budget and every transition is captured,
    /// including while an earlier wake is pending.
    pub input_edges: bool,
    /// An absolute timer alarm can wake the loop within its service budget.
    pub timer: bool,
    /// The monotonic clock continues to advance across the wait.
    pub clock: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Run another service pass now. Check every source for work.
    Service,
    /// Stay awake. Service again by this time or sooner if work arrives.
    PollUntil(u64),
    /// Candidate for an interrupt wait after arming the alarm and rechecking.
    /// None means the wait has no timed wake.
    Wait { alarm_us: Option<u64> },
}

impl Plan {
    /// Recheck a candidate using a fresh clock reading and pending-work snapshot
    /// after configuring wake sources and arming the alarm. The adapter must make
    /// this check and entry race-free, so later arrivals also prevent or end the
    /// wait. A false result requires another service pass for a Wait candidate.
    pub fn can_wait(self, now_us: u64, pending_work: bool) -> bool {
        matches!(self, Self::Wait { alarm_us } if alarm_us.is_none_or(|at| at > now_us))
            && !pending_work
    }
}

/// Plan after sampling controls, advancing the UI clock and updating Power.
/// Include runnable work with no timer, such as queued captures or a ready
/// shutdown step, in pending_work. The caller services every due source.
pub fn plan(
    now_us: u64,
    controls: &Controls,
    power: &Power,
    ui: &Ui,
    deadlines: Deadlines,
    wake: WakeSupport,
    pending_work: bool,
) -> Plan {
    if pending_work {
        return Plan::Service;
    }
    let verified = wake.input_edges && wake.timer && wake.clock;
    let mode = if verified { Wake::Edges } else { Wake::Poll };
    let other = deadlines
        .earliest()
        .into_iter()
        .chain(power.next_alarm_us(now_us, ui))
        .min();
    match controls.next_alarm_us(now_us, mode, other) {
        Some(at) if at <= now_us => Plan::Service,
        Some(at) if !verified => Plan::PollUntil(at),
        alarm_us => Plan::Wait { alarm_us },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        controls::Inputs,
        power::{State, Supply},
    };
    use opendac::ui::Event;

    const VERIFIED: WakeSupport = WakeSupport {
        input_edges: true,
        timer: true,
        clock: true,
    };
    const EMPTY: Deadlines = Deadlines {
        audio_us: None,
        media_us: None,
        battery_us: None,
        watchdog_us: None,
    };
    const UP: Inputs = Inputs {
        a: false,
        b: false,
        wheel: false,
        previous: false,
        next: false,
        play: false,
    };
    const DOWN: Inputs = Inputs { wheel: true, ..UP };

    #[test]
    fn idle_wait_requires_edges_timer_and_clock() {
        let controls = Controls::default();
        let power = Power::new(0, 0, 0);
        let ui = Ui::default();
        let idle = |wake| plan(2_000, &controls, &power, &ui, EMPTY, wake, false);

        assert_eq!(idle(VERIFIED), Plan::Wait { alarm_us: None });
        for support in [
            WakeSupport {
                input_edges: false,
                ..VERIFIED
            },
            WakeSupport {
                timer: false,
                ..VERIFIED
            },
            WakeSupport {
                clock: false,
                ..VERIFIED
            },
            WakeSupport::default(),
        ] {
            assert_eq!(idle(support), Plan::PollUntil(2_400));
        }
    }

    #[test]
    fn next_ui_tick_uses_a_whole_millisecond_boundary() {
        let controls = Controls::default();
        let power = Power::new(0, 0, 0);
        let mut ui = Ui::default();
        ui.export_result(true);
        let tick = |now, ui: &Ui| plan(now, &controls, &power, ui, EMPTY, VERIFIED, false);
        assert_eq!(
            tick(400, &ui),
            Plan::Wait {
                alarm_us: Some(1_800_000)
            }
        );
        ui.tick(1799);
        assert_eq!(
            tick(1_799_999, &ui),
            Plan::Wait {
                alarm_us: Some(1_800_000)
            }
        );
        ui.tick(1);
        assert_eq!(tick(1_800_000, &ui), Plan::Wait { alarm_us: None });
    }

    #[test]
    fn power_inactivity_deadline_survives_earlier_dimming() {
        let controls = Controls::default();
        let ui = Ui::default();
        let mut power = Power::new(321, 10, 100);
        let battery = Supply::Battery { fresh_adc: None };
        power.update(321, battery, false);
        let idle = |now, power: &Power| plan(now, &controls, power, &ui, EMPTY, VERIFIED, false);

        assert_eq!(
            idle(321, &power),
            Plan::Wait {
                alarm_us: Some(10_321)
            }
        );
        assert_eq!(
            idle(10_321, &power),
            Plan::Wait {
                alarm_us: Some(100_321)
            }
        );
        power.update(100_321, battery, false);
        assert!(matches!(power.state(), State::Stopping(..)));
        assert_eq!(
            plan(100_321, &controls, &power, &ui, EMPTY, VERIFIED, true),
            Plan::Service
        );
    }

    #[test]
    fn simultaneous_and_overdue_work_requires_service_in_either_mode() {
        let mut controls = Controls::default();
        controls.sample(0, DOWN, |_| unreachable!());
        let power = Power::new(0, 0, 0);
        let ui = Ui::default();
        let services = Deadlines {
            audio_us: Some(10_000),
            media_us: Some(10_000),
            battery_us: Some(10_000),
            watchdog_us: Some(10_000),
        };
        for (wake, expected) in [
            (
                VERIFIED,
                Plan::Wait {
                    alarm_us: Some(10_000),
                },
            ),
            (WakeSupport::default(), Plan::PollUntil(10_000)),
        ] {
            let idle = |now| plan(now, &controls, &power, &ui, services, wake, false);
            assert_eq!(idle(9_900), expected);
            assert_eq!(idle(10_000), Plan::Service);
            assert_eq!(idle(12_000), Plan::Service);
        }
    }

    #[test]
    fn recheck_catches_work_and_alarm_after_planning() {
        for alarm_us in [None, Some(100)] {
            let wait = Plan::Wait { alarm_us };
            assert!(wait.can_wait(99, false));
            assert!(!wait.can_wait(99, true));
        }
        assert!(
            !Plan::Wait {
                alarm_us: Some(100)
            }
            .can_wait(100, false)
        );
        assert!(!Plan::PollUntil(100).can_wait(99, false));
        assert!(!Plan::Service.can_wait(99, false));
    }

    #[test]
    fn wake_edge_schedules_debounce_and_hold_without_repeating_back() {
        let mut controls = Controls::default();
        let mut ui = crate::test_ui::timeout_editor();
        ui.tick(15_000);
        assert!(ui.asleep());
        let start = 15_000_400;
        let mut power = Power::new(0, 0, 0);
        let idle = |now, controls: &Controls, power: &Power, ui: &Ui| {
            plan(now, controls, power, ui, EMPTY, VERIFIED, false)
        };

        assert_eq!(
            idle(start, &controls, &power, &ui),
            Plan::Wait { alarm_us: None }
        );
        controls.sample(start, DOWN, |_| unreachable!());
        assert!(ui.asleep());
        let debounce = start + 10_000;
        assert_eq!(
            idle(start, &controls, &power, &ui),
            Plan::Wait {
                alarm_us: Some(debounce)
            }
        );
        let mut forward = |now, input, expected| {
            let mut count = 0;
            controls.sample(now, input, |event| {
                assert_eq!(Some(event), expected);
                count += 1;
                assert!(power.input(now, &mut ui, event));
            });
            assert_eq!(count, usize::from(expected.is_some()));
            idle(now, &controls, &power, &ui)
        };
        assert_eq!(
            forward(debounce, DOWN, Some(Event::WheelPress)),
            Plan::Wait {
                alarm_us: Some(start + 220_000)
            }
        );
        for (step, offset) in core::array::from_fn::<_, 11, _>(|i| 220_000 + 33_000 * i as u64)
            .windows(2)
            .enumerate()
        {
            assert_eq!(
                forward(
                    start + offset[0],
                    DOWN,
                    Some(Event::WheelPreview(step as u8 + 1))
                ),
                Plan::Wait {
                    alarm_us: Some(start + offset[1])
                }
            );
        }
        let hold = start + 550_000;
        forward(hold, DOWN, Some(Event::WheelHold));
        forward(hold + 1, UP, None);
        forward(hold + 10_001, UP, Some(Event::WheelRelease));
        assert!(!ui.asleep());
        assert_eq!(ui.next_change_ms(), Some(15_000));
    }

    #[test]
    fn frequent_audio_and_input_cannot_postpone_other_services() {
        let mut controls = Controls::default();
        let mut power = Power::new(0, 0, 0);
        let mut ui = Ui::default();
        let mut deadlines = Deadlines {
            audio_us: Some(100),
            media_us: Some(250),
            battery_us: Some(300),
            watchdog_us: Some(350),
        };
        let mut previous_us = 0;
        for at in [100, 200, 250, 300, 350, 400] {
            assert_eq!(
                plan(
                    previous_us,
                    &controls,
                    &power,
                    &ui,
                    deadlines,
                    VERIFIED,
                    false
                ),
                Plan::Wait { alarm_us: Some(at) }
            );
            controls.sample(at, UP, |_| unreachable!());
            power.input(at, &mut ui, Event::Rotate(1));
            assert_eq!(
                plan(at, &controls, &power, &ui, deadlines, VERIFIED, false),
                Plan::Service
            );
            if deadlines.audio_us == Some(at) {
                deadlines.audio_us = Some(at + 100);
            }
            for deadline in [
                &mut deadlines.media_us,
                &mut deadlines.battery_us,
                &mut deadlines.watchdog_us,
            ] {
                if *deadline == Some(at) {
                    *deadline = None;
                }
            }
            previous_us = at;
        }
    }
}
