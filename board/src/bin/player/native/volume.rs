//! Foreground policy for the CS43131 volume registers.

#[cfg(feature = "bench-gain")]
use opendac_board::codec::gain::BENCH_IRQ_PLAYER_LOUDEST;
use opendac_board::codec::gain::{IRQ_PLAYER_QUIETEST, irq_player_attenuation};
const STEP: u8 = 4; // At most 2 dB louder per update
const INTERVAL_US: u32 = 20_000;

pub(super) struct Volume {
    applied: Option<u8>,
    changed_at: u32,
    #[cfg(feature = "bench-gain")]
    bench: Option<u8>,
}

impl Volume {
    pub(super) const fn new() -> Self {
        Self {
            applied: None,
            changed_at: 0,
            #[cfg(feature = "bench-gain")]
            bench: None,
        }
    }

    #[cfg(target_arch = "arm")]
    pub(super) fn muted(&self) -> bool {
        self.applied.is_none()
    }

    fn target(&self, percent: u8) -> Option<u8> {
        #[cfg(feature = "bench-gain")]
        if percent == 100 && self.bench.is_some() {
            return self.bench;
        }
        irq_player_attenuation(percent)
    }

    #[cfg(feature = "bench-gain")]
    pub(super) fn clear_bench(&mut self) {
        self.bench = None;
    }

    #[cfg(feature = "bench-gain")]
    pub(super) fn bench_request(&mut self, code: u8, percent: u8, now: u32) -> [u8; 3] {
        let applied = self.applied.unwrap_or(0xff);
        let target = self.target(percent).unwrap_or(0xff);
        let ok = code == 0xff
            || (percent == 100
                && applied != 0xff
                && code <= BENCH_IRQ_PLAYER_LOUDEST
                && (code == BENCH_IRQ_PLAYER_LOUDEST
                    || (applied == target
                        && now.wrapping_sub(self.changed_at) >= INTERVAL_US
                        && applied.saturating_sub(code) <= STEP)));
        if ok && code != 0xff {
            self.bench = (code != BENCH_IRQ_PLAYER_LOUDEST).then_some(code);
        }
        [self.target(percent).unwrap_or(0xff), applied, u8::from(!ok)]
    }

    pub(super) fn update(&self, percent: u8, now: u32) -> Option<Option<u8>> {
        let next = match (self.target(percent), self.applied) {
            (None, _) => None,
            (Some(_), None) => Some(IRQ_PLAYER_QUIETEST),
            (Some(target), Some(applied)) if target >= applied => Some(target),
            (Some(target), Some(applied)) if now.wrapping_sub(self.changed_at) >= INTERVAL_US => {
                Some(target.max(applied.saturating_sub(STEP)))
            }
            _ => return None,
        };
        (next != self.applied).then_some(next)
    }

    pub(super) fn quiets(&self, value: Option<u8>) -> bool {
        match (value, self.applied) {
            (None, _) => true,
            (Some(next), Some(current)) => next >= current,
            _ => false,
        }
    }

    pub(super) fn ramp_due(&self, now: u32, reserve_ready: bool) -> bool {
        let elapsed = now.wrapping_sub(self.changed_at);
        let interval = if self.applied == Some(IRQ_PLAYER_QUIETEST) {
            2 * INTERVAL_US
        } else {
            INTERVAL_US
        };
        elapsed >= 8 * INTERVAL_US || (reserve_ready && elapsed >= interval)
    }

    pub(super) fn applied(&mut self, value: Option<u8>, now: u32) {
        self.applied = value;
        self.changed_at = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loud_changes_are_coalesced_and_mute_and_lower_limits_apply_immediately() {
        let mut volume = Volume::new();
        let now = u32::MAX - 10_000;
        assert_eq!(volume.update(0, now), None);
        assert_eq!(volume.update(100, now), Some(Some(IRQ_PLAYER_QUIETEST)));
        volume.applied(Some(IRQ_PLAYER_QUIETEST), now);
        assert_eq!(volume.update(100, now.wrapping_add(19_999)), None);
        let now = now.wrapping_add(20_000);
        assert_eq!(
            volume.update(100, now),
            Some(Some(IRQ_PLAYER_QUIETEST - STEP))
        );
        volume.applied(volume.target(100), now);
        assert_eq!(volume.update(25, now), Some(volume.target(25)));
        assert_eq!(volume.update(0, now), Some(None));
        volume.applied(None, now);
        assert_eq!(volume.update(100, now), Some(Some(IRQ_PLAYER_QUIETEST)));
    }

    #[test]
    fn high_rate_ramp_waits_for_reserve_with_a_bounded_deferral() {
        let mut volume = Volume::new();
        let start = u32::MAX - 10_000;
        volume.applied(Some(40), start);
        assert!(volume.quiets(None));
        assert!(volume.quiets(Some(41)));
        assert!(!volume.quiets(Some(39)));
        assert!(!volume.ramp_due(start.wrapping_add(19_999), true));
        assert!(volume.ramp_due(start.wrapping_add(20_000), true));
        assert!(!volume.ramp_due(start.wrapping_add(159_999), false));
        assert!(volume.ramp_due(start.wrapping_add(160_000), false));
        volume.applied(Some(IRQ_PLAYER_QUIETEST), start);
        assert!(!volume.ramp_due(start.wrapping_add(39_999), true));
        assert!(volume.ramp_due(start.wrapping_add(40_000), true));
    }

    #[test]
    #[cfg(not(feature = "bench-gain"))]
    fn irq_curve_spans_145_to_zero_with_nearest_half_db_rounding() {
        let volume = Volume::new();
        assert_eq!(volume.target(0), None);
        for percent in 1..=100 {
            let code = (f64::from(100 - percent) * 145.0 / 99.0).round() as u8;
            assert_eq!(volume.target(percent), Some(code));
        }
        assert_eq!(volume.target(u8::MAX), Some(0));
    }

    #[test]
    #[cfg(feature = "bench-gain")]
    fn bench_curve_adds_25_half_db_steps_after_rounding() {
        use opendac_board::codec::gain::player_attenuation;

        let volume = Volume::new();
        assert_eq!(volume.target(0), None);
        assert_eq!(volume.target(1), Some(145));
        assert_eq!(volume.target(100), Some(61));
        for percent in 1..=u8::MAX {
            assert_eq!(
                volume.target(percent),
                player_attenuation(percent).map(|code| code + 25)
            );
        }
    }

    #[cfg(feature = "bench-gain")]
    #[test]
    fn bench_steps_require_verified_settled_gain_and_allow_immediate_return() {
        let mut volume = Volume::new();
        assert_eq!(volume.bench_request(59, 100, 0), [61, 255, 1]);
        volume.applied(Some(145), 0);
        assert_eq!(volume.bench_request(255, 100, 0), [61, 145, 0]);
        volume.applied(Some(61), 0);
        assert_eq!(volume.bench_request(62, 100, 20_000), [61, 61, 1]);
        assert_eq!(volume.bench_request(59, 100, 19_999), [61, 61, 1]);
        assert_eq!(volume.bench_request(56, 100, 20_000), [61, 61, 1]);
        assert_eq!(volume.bench_request(59, 100, 20_000), [59, 61, 0]);
        assert_eq!(volume.bench_request(55, 100, 40_000), [59, 61, 1]);
        assert_eq!(volume.update(100, 40_000), Some(Some(59)));
        volume.applied(Some(59), 40_000);
        assert_eq!(volume.bench_request(55, 100, 60_000), [55, 59, 0]);
        assert_eq!(volume.bench_request(61, 100, 60_001), [61, 59, 0]);
        assert_eq!(volume.update(100, 60_001), Some(Some(61)));
        volume.bench_request(55, 100, 60_002);
        volume.clear_bench();
        assert_eq!(volume.bench_request(54, 99, 80_000)[2], 1);
        assert_eq!(volume.bench_request(255, 100, 80_000), [61, 59, 0]);

        volume.applied(Some(61), 80_000);
        for (step, code) in (0..61u8).rev().step_by(4).enumerate() {
            let now = 80_000 + (step as u32 + 1) * INTERVAL_US;
            assert_eq!(volume.bench_request(code, 100, now)[2], 0);
            assert_eq!(volume.update(100, now), Some(Some(code)));
            volume.applied(Some(code), now);
        }
        assert_eq!(volume.bench_request(255, 100, 400_000), [0, 0, 0]);
    }
}
