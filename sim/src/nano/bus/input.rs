//! Translate host gestures to levels held across the firmware's polling windows.

use std::collections::VecDeque;

use opendac::ui::Event;

const PLAY: u32 = 1 << 1;
const SELECT: u32 = 1 << 5;
pub(super) const PINS: u32 = PLAY | SELECT | (3 << 14);
const RELEASED: u16 = 1023;

#[derive(Default)]
pub(super) struct Input {
    pub(super) retail: bool,
    queue: VecDeque<Event>,
    phase: usize,
    turn_edge: bool,
    hold: Option<Hold>,
    pub(super) wheel_since_us: Option<u64>,
    startup: Option<u64>,
    ready_at: u64,
}

struct Hold {
    pins: u32,
    adc: u16,
    until: u64,
    release_us: u64,
}

impl Input {
    pub(super) fn enqueue(&mut self, event: Event) {
        if !matches!(
            event,
            Event::Export
                | Event::Rotate(0)
                | Event::WheelPreview(_)
                | Event::WheelClick
                | Event::WheelHold
        ) {
            self.queue.push_back(event);
        }
    }

    pub(super) fn pins(&mut self, now_us: u64, sampling: bool) -> u32 {
        if sampling {
            self.advance(now_us);
        }
        let pins = self.hold.as_ref().map_or(PLAY, |hold| hold.pins);
        pins | (u32::from(self.wheel_since_us.is_some()) * SELECT)
            | [0, 1 << 15, 3 << 14, 1 << 14][self.phase]
    }

    pub(super) fn set_wheel_phase(&mut self, phase: usize) {
        assert!(phase < 4);
        self.phase = phase;
    }

    pub(super) fn adc(&self) -> u16 {
        self.hold.as_ref().map_or(RELEASED, |hold| hold.adc)
    }

    fn advance(&mut self, now_us: u64) {
        // The GPIO startup filter and the ADC ladder must see stable release.
        let startup = self.startup.get_or_insert(now_us + 40_000);
        if now_us < *startup || now_us < self.ready_at {
            return;
        }
        if let Some(hold) = &self.hold {
            if now_us >= hold.until {
                self.ready_at = now_us + hold.release_us;
                self.hold = None;
            }
            return;
        }

        let Some(event) = self.queue.front_mut() else {
            return;
        };
        // Retail guests use a faster SysTick clock than the board's 48 MHz
        // time base. Stretch synthetic taps across their debounce windows.
        let tap = if self.retail { 350_000 } else { 25_000 };
        let (pins, adc, hold_us, release_us) = match event {
            Event::WheelPress | Event::WheelRelease => {
                self.wheel_since_us = (*event == Event::WheelPress).then_some(now_us);
                self.ready_at = now_us + 25_000;
                self.queue.pop_front();
                return;
            }
            Event::Rotate(detents) => {
                self.phase = (self.phase + if *detents > 0 { 1 } else { 3 }) % 4;
                self.ready_at = now_us + if self.retail { 15_000 } else { 1_000 };
                self.turn_edge = !self.turn_edge;
                if !self.turn_edge {
                    *detents -= detents.signum();
                    if *detents == 0 {
                        self.queue.pop_front();
                    }
                }
                return;
            }
            Event::Select => (PLAY | SELECT, RELEASED, tap, 25_000),
            Event::Back => (PLAY | SELECT, RELEASED, 575_000, 25_000),
            Event::Play => (0, RELEASED, tap, 45_000),
            Event::Stop => (0, RELEASED, 575_000, 45_000),
            Event::Previous => (PLAY, 125, 45_000, 45_000),
            Event::Next => (PLAY, 35, 45_000, 45_000),
            _ => unreachable!("event has no GPIO representation"),
        };
        self.queue.pop_front();
        self.hold = Some(Hold {
            pins,
            adc,
            until: now_us + hold_us,
            release_us,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_wheel_survives_turn_edges_and_releases_after_a_quick_click() {
        let mut input = Input::default();
        input.enqueue(Event::WheelPress);
        input.enqueue(Event::Rotate(1));
        input.enqueue(Event::WheelRelease);
        assert_eq!(input.pins(0, true), PLAY);
        assert_eq!(input.pins(40_000, true), PLAY | SELECT);
        assert_eq!(input.pins(64_999, true), PLAY | SELECT);
        assert_eq!(input.pins(65_000, true), PLAY | SELECT | (1 << 15));
        assert_eq!(input.pins(66_000, true), PINS);
        assert_eq!(input.pins(67_000, true), PINS & !SELECT);
    }
}
