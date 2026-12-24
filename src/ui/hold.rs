//! Extended holds of an already debounced press. Back remains owned by Controls.
use super::display::WheelStage;

pub const SHUTDOWN_PREVIEW_MS: u64 = 1500;
pub const SHUTDOWN_MS: u64 = 3000;
pub const LOADER_MS: u64 = 1500;
pub const FLASH_MS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Wheel,
    Loader,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Shutdown,
    Loader,
}

#[derive(Default)]
pub struct Hold {
    active: Option<(Gesture, u64)>,
}

fn bars(elapsed: u64, duration: u64) -> u8 {
    (21 * elapsed.min(duration) / duration) as u8
}

impl Hold {
    pub fn begin(&mut self, gesture: Gesture, now_ms: u64) {
        self.active.get_or_insert((gesture, now_ms));
    }

    pub fn cancel(&mut self) {
        self.active = None;
    }

    pub fn preview(&self, now_ms: u64) -> Option<(WheelStage, u8)> {
        let (gesture, start) = self.active?;
        let elapsed = now_ms.saturating_sub(start);
        Some(match gesture {
            Gesture::Loader => (WheelStage::Loader, bars(elapsed, LOADER_MS)),
            Gesture::Wheel if elapsed >= SHUTDOWN_PREVIEW_MS => (
                WheelStage::Shutdown,
                bars(
                    elapsed - SHUTDOWN_PREVIEW_MS,
                    SHUTDOWN_MS - SHUTDOWN_PREVIEW_MS,
                ),
            ),
            Gesture::Wheel => return None,
        })
    }

    /// Consume before dispatch, including on rejection. An early release
    /// cancels. A release at or after the deadline still counts as a full hold.
    pub fn advance(&mut self, now_ms: u64, release: Option<Gesture>) -> Option<Action> {
        let (gesture, start) = self.active?;
        let elapsed = now_ms.saturating_sub(start);
        let released = release == Some(gesture);
        let action = match gesture {
            Gesture::Loader if elapsed >= LOADER_MS => Some(Action::Loader),
            Gesture::Wheel if elapsed >= SHUTDOWN_MS => Some(Action::Shutdown),
            _ => None,
        };
        if released || action.is_some() {
            self.cancel();
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_and_skipped_ticks() {
        for gesture in [Gesture::Wheel, Gesture::Loader] {
            for threshold in [550, 1500, 3000] {
                for elapsed in threshold - 1..=threshold + 1 {
                    for tick in [false, true] {
                        let mut h = Hold::default();
                        h.begin(gesture, 71);
                        let now = 71 + elapsed;
                        let before = if tick { h.advance(now, None) } else { None };
                        let on_release = h.advance(now, Some(gesture));
                        let expected = match gesture {
                            Gesture::Loader if elapsed >= 1500 => Some(Action::Loader),
                            Gesture::Wheel if elapsed >= 3000 => Some(Action::Shutdown),
                            _ => None,
                        };
                        if tick {
                            assert_eq!(before, expected);
                            assert_eq!(on_release, None);
                        } else {
                            assert_eq!(on_release, expected);
                        }
                        assert_eq!(h.advance(now + 8000, None), None);
                        assert_eq!(h.preview(now), None);
                    }
                }
            }
        }
    }
    #[test]
    fn progress_and_interruption() {
        let mut h = Hold::default();
        h.begin(Gesture::Wheel, 0);
        h.begin(Gesture::Loader, 900);
        assert_eq!(h.preview(1499), None);
        for (t, n) in [(1500, 0), (2250, 10), (2999, 20), (3000, 21), (8000, 21)] {
            assert_eq!(h.preview(t), Some((WheelStage::Shutdown, n)));
        }
        h.cancel();
        assert_eq!(h.advance(8000, Some(Gesture::Wheel)), None);
    }
}
