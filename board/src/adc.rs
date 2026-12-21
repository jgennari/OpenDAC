//! Channel 1 key ladder for the optional player diagnostic. See docs/adc.md.

use opendac::ui::Event;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Level {
    #[default]
    Unknown,
    Released,
    Next,
    Previous,
}

fn level(count: u16) -> Level {
    // Installed 1.6 M0+15e78..15ede. Require full release (minimum reset).
    match count {
        0..=69 => Level::Next,
        70..=183 => Level::Previous,
        // Physical Play is GPIO2.1. Ignore the stock analog alias.
        1020..=1023 => Level::Released,
        _ => Level::Unknown,
    }
}

/// Arm only after stable idle. Emit once on stable release. Require fresh
/// samples at least 5 ms apart, even when the display transfer runs late.
#[derive(Default)]
pub struct Ladder {
    last: Level,
    repeats: u8,
    stable: Level,
}

impl Ladder {
    /// Discard a gesture when the separate GPIO Play source has priority.
    pub fn inhibit(&mut self) {
        *self = Self::default();
    }

    pub fn sample(&mut self, count: u16) -> Option<Event> {
        let raw = level(count);
        if raw != self.last {
            self.last = raw;
            self.repeats = 0;
            return None;
        }
        self.repeats = self.repeats.saturating_add(1);
        if self.repeats != 2 {
            return None;
        }

        // Three matching samples span >=10 ms. A sustained gap or a
        // different key without a release invalidates the gesture.
        if raw == Level::Released {
            let old = core::mem::replace(&mut self.stable, raw);
            return match old {
                Level::Next => Some(Event::Next),
                Level::Previous => Some(Event::Previous),
                _ => None,
            };
        }
        if self.stable == Level::Released || self.stable == raw {
            self.stable = raw;
        } else {
            self.stable = Level::Unknown;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle(keys: &mut Ladder, count: u16) -> Option<Event> {
        assert_eq!(keys.sample(count), None);
        assert_eq!(keys.sample(count), None);
        keys.sample(count)
    }

    #[test]
    fn exhaustive_bands_and_release_boundary() {
        for count in 0..=1024 {
            let mut keys = Ladder::default();
            assert_eq!(settle(&mut keys, 1020), None);
            assert_eq!(settle(&mut keys, count), None);
            let expected = match count {
                0..70 => Some(Event::Next),
                70..184 => Some(Event::Previous),
                _ => None,
            };
            assert_eq!(settle(&mut keys, 1023), expected, "{count}");
        }
    }

    #[test]
    fn boot_hold_glitches_bounce_and_single_release() {
        let mut keys = Ladder::default();
        for count in [
            0, 0, 0, 0, 1023, 1023, 0, 0, 0, 1023, 1023, 1023, 75, 75, 1023, 1023, 1023, 10, 10,
            10, 1023, 1023, 10,
        ] {
            assert_eq!(keys.sample(count), None);
        }
        for _ in 0..300 {
            assert_eq!(keys.sample(10), None);
        }
        assert_eq!(settle(&mut keys, 1023), Some(Event::Next));
        for _ in 0..300 {
            assert_eq!(keys.sample(1023), None);
        }
    }

    #[test]
    fn ambiguous_gestures_and_gpio_overlap_require_rearming() {
        let mut keys = Ladder::default();
        for count in [1023, 0, 184, 1023, 69, 70, 1023, 200, 1019, 1023, 210] {
            assert_eq!(settle(&mut keys, count), None);
        }
        assert_eq!(settle(&mut keys, 1023), None);
        assert_eq!(settle(&mut keys, 121), None);
        keys.inhibit();
        assert_eq!(settle(&mut keys, 121), None);
        assert_eq!(settle(&mut keys, 1020), None);
        assert_eq!(settle(&mut keys, 121), None);
        assert_eq!(settle(&mut keys, 1020), Some(Event::Previous));
    }
}
