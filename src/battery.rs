//! Battery observations, factory gauge and estimated display state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Supply {
    #[default]
    Battery,
    Usb,
    Charging,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    pub supply: Supply,
    /// Factory threshold band from zero to four, when fresh.
    pub level: Option<u8>,
    pub low: bool,
    /// Estimated remaining percentage, absent without a fresh reading.
    pub percent: Option<u8>,
}

const BATTERY_THRESHOLDS: [u16; 5] = [3450, 3570, 3718, 3802, 4020];
const CHARGING_THRESHOLDS: [u16; 5] = [3450, 3856, 3920, 4050, 4200];
const BAND: u16 = 20;
const FILTER_SAMPLES: i8 = 16;
const LOW_SAMPLES: u8 = 21;
const MAX_LEVEL: u8 = 4;
const INVALID_SAMPLE: u16 = u16::MAX;

/// Age at which a conversion expires, using the same clock as `observe`.
pub const SAMPLE_STALE_MS: u32 = 2_000;
const ANIMATION_STEP_MS: u32 = 250;
const FULL_CHECK_MS: u32 = 1_000;

/// Independently confirmed charging state for the current USB connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChargeEvidence {
    #[default]
    Unconfirmed,
    Charging,
    Full,
}

/// Caller-supplied evidence for the current observation. Percentages come from
/// an independently validated calibration or an explicitly injected fixture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayEvidence {
    pub charge: ChargeEvidence,
    pub percent: Option<u8>,
}

/// Factory-inspired display model driven by fresh channel 0 conversions and
/// the current USB and GPIO observations. Runs on a wrapping millisecond clock.
pub struct Gauge {
    sample_at: u32,
    animation_at: u32,
    full_check_at: u32,
    scaled: u16,
    level: u8,
    filter_count: i8,
    low_count: u8,
    usb: bool,
    full: bool,
}

impl Gauge {
    pub const fn new() -> Self {
        Self {
            sample_at: 0,
            animation_at: 0,
            full_check_at: 0,
            scaled: INVALID_SAMPLE,
            level: 0,
            filter_count: 0,
            low_count: 0,
            usb: false,
            full: false,
        }
    }

    /// Pass each completed conversion exactly once. `None` still updates USB,
    /// the clock and GPIO, while an out-of-range conversion invalidates the ADC.
    pub fn observe(&mut self, now_ms: u32, raw: Option<u16>, usb: bool, gpio23: bool) {
        if usb != self.usb {
            self.usb = usb;
            self.full = false;
            self.animation_at = now_ms;
            self.full_check_at = now_ms;
            self.level = 0;
            self.scaled = INVALID_SAMPLE;
        }

        let had_fresh_sample = self.fresh(now_ms);
        if !had_fresh_sample || raw.is_some_and(|raw| raw >= 1024) {
            self.scaled = INVALID_SAMPLE;
            self.filter_count = 0;
            self.low_count = 0;
        }

        if let Some(raw) = raw.filter(|&raw| raw < 1024) {
            self.scaled = ((u32::from(raw) * 5000) >> 10) as u16;
            self.sample_at = now_ms;
            if !usb {
                if had_fresh_sample {
                    self.filter_level();
                } else {
                    self.level = Self::threshold_level(self.scaled, &BATTERY_THRESHOLDS);
                }
                if self.scaled < BATTERY_THRESHOLDS[0] {
                    self.low_count = (self.low_count + 1).min(LOW_SAMPLES);
                } else {
                    self.low_count = 0;
                }
            }
        }

        if usb {
            self.advance_animation(now_ms);
            let elapsed = now_ms.wrapping_sub(self.full_check_at);
            if !self.full && elapsed >= FULL_CHECK_MS {
                self.full_check_at = now_ms.wrapping_sub(elapsed % FULL_CHECK_MS);
                self.full = gpio23 || (self.fresh(now_ms) && self.scaled > CHARGING_THRESHOLDS[4]);
            }
        }
    }

    /// Estimate capacity by interpolating between the five factory anchors.
    /// These percentages are an OpenDAC approximation, independent of the
    /// animated charge bars. No charger or shutdown decisions use this value.
    pub fn factory_display(&self, now_ms: u32) -> Battery {
        let mut out = self.display(now_ms);
        if !self.fresh(now_ms) {
            return out;
        }
        let thresholds = if self.usb {
            if self.full {
                return Battery {
                    supply: Supply::Full,
                    level: Some(MAX_LEVEL),
                    percent: Some(100),
                    low: false,
                };
            }
            out.supply = Supply::Charging;
            out.level = Some(self.animation_level(now_ms));
            CHARGING_THRESHOLDS
        } else {
            BATTERY_THRESHOLDS
        };
        let band = Self::threshold_level(self.scaled, &thresholds).min(3) as usize;
        let base = thresholds[band];
        let width = thresholds[band + 1] - base;
        let offset = self.scaled.saturating_sub(base).min(width);
        let percent = 25 * band as u8 + (25 * offset / width) as u8;
        out.percent = Some(if self.usb { percent.min(99) } else { percent });
        out
    }

    /// Raw bands and USB presence, without estimates.
    pub fn display(&self, now_ms: u32) -> Battery {
        if self.usb {
            return Battery {
                supply: Supply::Usb,
                ..Battery::default()
            };
        }
        let fresh = self.fresh(now_ms);
        Battery {
            supply: Supply::Battery,
            level: fresh.then_some(self.level),
            low: fresh && self.low_count == LOW_SAMPLES,
            percent: None,
        }
    }

    /// Apply independent evidence to the model for the current observation.
    /// A full indication requires both the factory latch and confirmation.
    pub fn display_with_evidence(&self, now_ms: u32, evidence: DisplayEvidence) -> Battery {
        let mut battery = self.display(now_ms);
        let fresh = self.fresh(now_ms);
        if self.usb {
            match evidence.charge {
                ChargeEvidence::Charging => {
                    battery.supply = Supply::Charging;
                    battery.level = fresh.then(|| self.animation_level(now_ms));
                }
                ChargeEvidence::Full if self.full => {
                    battery.supply = Supply::Full;
                    battery.level = fresh.then_some(MAX_LEVEL);
                }
                _ => {}
            }
        }
        if fresh && battery.supply != Supply::Usb {
            battery.percent = evidence.percent.filter(|&percent| percent <= 100);
        }
        battery
    }

    fn fresh(&self, now_ms: u32) -> bool {
        self.scaled != INVALID_SAMPLE && now_ms.wrapping_sub(self.sample_at) < SAMPLE_STALE_MS
    }

    fn threshold_level(scaled: u16, thresholds: &[u16; 5]) -> u8 {
        thresholds[1..]
            .iter()
            .take_while(|&&threshold| scaled > threshold)
            .count() as u8
    }

    fn filter_level(&mut self) {
        let level = usize::from(self.level);
        if self.level < MAX_LEVEL && self.scaled > BATTERY_THRESHOLDS[level + 1] + BAND {
            self.filter_count = self.filter_count.max(0) + 1;
        } else if self.level > 0 && self.scaled < BATTERY_THRESHOLDS[level] - BAND {
            self.filter_count = self.filter_count.min(0) - 1;
        } else {
            self.filter_count = 0;
        }

        if self.filter_count == FILTER_SAMPLES {
            self.level += 1;
            self.filter_count = 0;
        } else if self.filter_count == -FILTER_SAMPLES {
            self.level -= 1;
            self.filter_count = 0;
        }
    }

    fn animation_level(&self, now_ms: u32) -> u8 {
        let steps = now_ms.wrapping_sub(self.animation_at) / ANIMATION_STEP_MS;
        let until_wrap = u32::from(MAX_LEVEL + 1 - self.level);
        if steps < until_wrap {
            return self.level + steps as u8;
        }
        let floor = if self.fresh(now_ms) {
            Self::threshold_level(self.scaled, &CHARGING_THRESHOLDS)
        } else {
            0
        };
        let cycle = u32::from(MAX_LEVEL + 1 - floor);
        floor + ((steps - until_wrap) % cycle) as u8
    }

    fn advance_animation(&mut self, now_ms: u32) {
        let elapsed = now_ms.wrapping_sub(self.animation_at);
        if elapsed >= ANIMATION_STEP_MS {
            self.level = self.animation_level(now_ms);
            self.animation_at = now_ms.wrapping_sub(elapsed % ANIMATION_STEP_MS);
        }
    }
}

impl Default for Gauge {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_evidence(gauge: &Gauge, now_ms: u32, charge: ChargeEvidence) -> Battery {
        gauge.display_with_evidence(
            now_ms,
            DisplayEvidence {
                charge,
                percent: Some(68),
            },
        )
    }

    #[test]
    fn gauge_fits_embedded_state_budget() {
        const GAUGE: Gauge = Gauge::new();
        assert!(core::mem::size_of::<Gauge>() <= 20);
        assert_eq!(GAUGE.display(0), Battery::default());
    }

    #[test]
    fn battery_seed_covers_all_thresholds() {
        for (raw, expected) in [
            (0, 0),
            (706, 0),
            (707, 0),
            (731, 0),
            (732, 1),
            (761, 1),
            (762, 2),
            (778, 2),
            (779, 3),
            (823, 3),
            (824, 4),
            (1023, 4),
        ] {
            let mut gauge = Gauge::new();
            gauge.observe(0, Some(raw), false, false);
            assert_eq!(gauge.display(0).level, Some(expected), "raw {raw}");
        }
        for (level, &threshold) in BATTERY_THRESHOLDS.iter().enumerate() {
            assert_eq!(
                Gauge::threshold_level(threshold, &BATTERY_THRESHOLDS),
                level.saturating_sub(1) as u8
            );
            assert_eq!(
                Gauge::threshold_level(threshold + 1, &BATTERY_THRESHOLDS),
                level as u8
            );
        }
    }

    #[test]
    fn hysteresis_requires_sixteen_samples_in_each_direction() {
        let mut gauge = Gauge::new();
        gauge.observe(0, Some(731), false, false);
        for now in 1..=32 {
            gauge.observe(now, Some(735), false, false); // 3588, within the band.
        }
        assert_eq!(gauge.display(32).level, Some(0));

        for now in 33..=48 {
            gauge.observe(now, Some(736), false, false); // 3593, above the band.
            assert_eq!(gauge.display(now).level, Some(u8::from(now == 48)));
        }

        for now in 49..=80 {
            gauge.observe(now, Some(728), false, false); // 3554, within the band.
        }
        assert_eq!(gauge.display(80).level, Some(1));

        for now in 81..=96 {
            gauge.observe(now, Some(727), false, false); // 3549, below the band.
            assert_eq!(gauge.display(now).level, Some(u8::from(now != 96)));
        }
    }

    #[test]
    fn noisy_samples_cancel_pending_band_changes() {
        let mut gauge = Gauge::new();
        gauge.observe(0, Some(770), false, false);
        for now in 1..=90 {
            let raw = match now % 3 {
                0 => 770,
                1 => 900,
                _ => 710,
            };
            gauge.observe(now, Some(raw), false, false);
            assert_eq!(gauge.display(now).level, Some(2));
        }
        for now in 91..=106 {
            gauge.observe(now, Some(900), false, false);
            gauge.observe(now, None, false, false);
        }
        assert_eq!(gauge.display(106).level, Some(3));
    }

    #[test]
    fn low_trips_on_sample_twenty_one_and_recovers_on_raw_707() {
        let mut gauge = Gauge::new();
        for now in 0..21 {
            gauge.observe(now, Some(706), false, false);
            gauge.observe(now, None, false, false);
            assert_eq!(gauge.display(now).low, now == 20);
        }
        for now in 21..350 {
            gauge.observe(now, Some(706), false, false);
            assert!(gauge.display(now).low);
        }
        gauge.observe(350, Some(707), false, false);
        assert_eq!(gauge.display(350).level, Some(0));
        assert!(!gauge.display(350).low);
    }

    #[test]
    fn valid_recovery_invalid_adc_usb_and_expiry_break_low_runs() {
        for interruption in [Some(707), Some(1024), None, Some(u16::MAX)] {
            let mut gauge = Gauge::new();
            for now in 0..20 {
                gauge.observe(now, Some(706), false, false);
            }
            let now = if interruption.is_none() { 2019 } else { 20 };
            let usb = interruption == Some(u16::MAX);
            let raw = if usb { Some(706) } else { interruption };
            gauge.observe(now, raw, usb, false);
            assert!(!gauge.display(now).low);
            for offset in 1..=21 {
                gauge.observe(now + offset, Some(706), false, false);
                assert_eq!(gauge.display(now + offset).low, offset == 21);
            }
        }
    }

    #[test]
    fn stale_and_invalid_adc_hide_level_low_and_percent() {
        let mut gauge = Gauge::new();
        for now in 0..21 {
            gauge.observe(now, Some(706), false, false);
        }
        let stale_at = 20 + SAMPLE_STALE_MS;
        assert!(gauge.display(stale_at - 1).low);
        assert_eq!(gauge.display(stale_at - 1).level, Some(0));
        assert_eq!(gauge.display(stale_at), Battery::default());
        assert_eq!(
            with_evidence(&gauge, stale_at, ChargeEvidence::Unconfirmed),
            Battery::default()
        );

        gauge.observe(stale_at, Some(824), false, false);
        assert_eq!(gauge.display(stale_at).level, Some(4));
        gauge.observe(stale_at + 1, Some(u16::MAX), false, false);
        assert_eq!(gauge.display(stale_at + 1), Battery::default());
    }

    #[test]
    fn battery_freshness_and_usb_timers_cross_clock_wrap() {
        let start = u32::MAX - 100;
        let mut gauge = Gauge::new();
        gauge.observe(start, Some(800), false, false);
        assert_eq!(gauge.display(0).level, Some(3));
        assert_eq!(
            gauge.display(start.wrapping_add(SAMPLE_STALE_MS)),
            Battery::default()
        );

        gauge.observe(start, Some(800), true, false);
        let step = start.wrapping_add(ANIMATION_STEP_MS);
        assert_eq!(
            with_evidence(&gauge, step, ChargeEvidence::Charging).level,
            Some(1)
        );
        let check = start.wrapping_add(FULL_CHECK_MS);
        gauge.observe(check, None, true, true);
        assert_eq!(
            with_evidence(&gauge, check, ChargeEvidence::Full).supply,
            Supply::Full
        );
    }

    #[test]
    fn animation_wraps_through_each_charging_threshold_band() {
        for (raw, floor) in [
            (706, 0),
            (707, 0),
            (789, 0),
            (790, 1),
            (803, 1),
            (804, 2),
            (829, 2),
            (830, 3),
            (860, 3),
            (861, 4),
        ] {
            let mut gauge = Gauge::new();
            gauge.observe(0, Some(raw), true, false);
            for step in 0..=4 {
                let now = step * ANIMATION_STEP_MS;
                assert_eq!(
                    with_evidence(&gauge, now, ChargeEvidence::Charging).level,
                    Some(step as u8)
                );
            }
            let wrap = 5 * ANIMATION_STEP_MS;
            gauge.observe(wrap, None, true, false);
            assert_eq!(
                with_evidence(&gauge, wrap, ChargeEvidence::Charging).level,
                Some(floor),
                "raw {raw}"
            );
            assert_eq!(
                with_evidence(&gauge, wrap + ANIMATION_STEP_MS, ChargeEvidence::Charging).level,
                Some((floor + 1).min(4))
            );
            assert_eq!(
                with_evidence(&gauge, SAMPLE_STALE_MS, ChargeEvidence::Charging).level,
                None
            );
        }
    }

    #[test]
    fn timed_full_latches_from_gpio_without_adc() {
        let mut gauge = Gauge::new();
        gauge.observe(0, None, true, true);
        gauge.observe(FULL_CHECK_MS - 1, None, true, true);
        assert_eq!(
            with_evidence(&gauge, FULL_CHECK_MS - 1, ChargeEvidence::Full).supply,
            Supply::Usb
        );
        gauge.observe(FULL_CHECK_MS, None, true, true);
        gauge.observe(2 * FULL_CHECK_MS, None, true, false);
        assert_eq!(
            with_evidence(&gauge, 2 * FULL_CHECK_MS, ChargeEvidence::Full),
            Battery {
                supply: Supply::Full,
                ..Battery::default()
            }
        );
        assert_eq!(gauge.display(2 * FULL_CHECK_MS).supply, Supply::Usb);
    }

    #[test]
    fn timed_full_latches_from_voltage_with_gpio_low() {
        let mut gauge = Gauge::new();
        gauge.observe(0, Some(860), true, false);
        gauge.observe(FULL_CHECK_MS, None, true, false);
        assert_eq!(
            with_evidence(&gauge, FULL_CHECK_MS, ChargeEvidence::Full).supply,
            Supply::Usb
        );
        gauge.observe(2 * FULL_CHECK_MS, Some(861), true, false);
        assert_eq!(
            with_evidence(&gauge, 2 * FULL_CHECK_MS, ChargeEvidence::Full),
            Battery {
                supply: Supply::Full,
                level: Some(4),
                low: false,
                percent: Some(68),
            }
        );
    }

    #[test]
    fn stale_voltage_cannot_set_full_and_unplug_discards_the_latch() {
        let mut gauge = Gauge::new();
        gauge.observe(0, Some(861), true, false);
        gauge.observe(SAMPLE_STALE_MS, None, true, false);
        assert_eq!(
            with_evidence(&gauge, SAMPLE_STALE_MS, ChargeEvidence::Full).supply,
            Supply::Usb
        );
        gauge.observe(3000, Some(861), true, false);
        assert_eq!(
            with_evidence(&gauge, 3000, ChargeEvidence::Full).supply,
            Supply::Full
        );

        gauge.observe(3001, None, false, true);
        assert_eq!(
            with_evidence(&gauge, 3001, ChargeEvidence::Full),
            Battery::default()
        );
        gauge.observe(3002, Some(824), false, false);
        assert_eq!(gauge.display(3002).level, Some(4));
        gauge.observe(3003, Some(800), true, false);
        gauge.observe(4003, None, true, false);
        assert_eq!(
            with_evidence(&gauge, 4003, ChargeEvidence::Full).supply,
            Supply::Usb
        );
    }

    #[test]
    fn injected_evidence_does_not_change_raw_bands() {
        let mut gauge = Gauge::new();
        gauge.observe(0, Some(800), false, false);
        assert_eq!(
            with_evidence(&gauge, 0, ChargeEvidence::Unconfirmed).percent,
            Some(68)
        );
        assert_eq!(
            gauge
                .display_with_evidence(
                    0,
                    DisplayEvidence {
                        percent: Some(101),
                        ..DisplayEvidence::default()
                    }
                )
                .percent,
            None
        );
        assert_eq!(gauge.display(0).percent, None);

        gauge.observe(1, Some(800), true, false);
        assert_eq!(
            with_evidence(&gauge, 1, ChargeEvidence::Unconfirmed),
            Battery {
                supply: Supply::Usb,
                ..Battery::default()
            }
        );
        assert_eq!(
            with_evidence(&gauge, 1, ChargeEvidence::Charging),
            Battery {
                supply: Supply::Charging,
                level: Some(0),
                low: false,
                percent: Some(68),
            }
        );
        assert_eq!(gauge.display(1).supply, Supply::Usb);
    }

    #[test]
    fn factory_estimates_cover_both_tables_and_clear_on_detach_or_timeout() {
        for usb in [false, true] {
            let mut previous = 0;
            for raw in 0..=1023 {
                let mut g = Gauge::new();
                g.observe(0, Some(raw), usb, false);
                let pct = g.factory_display(0).percent.unwrap();
                assert!((previous..=100).contains(&pct));
                previous = pct;
                if raw == 800 {
                    assert_eq!(pct, if usb { 44 } else { 86 });
                }
            }
            assert_eq!(previous, if usb { 99 } else { 100 });
        }
        for (raw, gpio) in [(800, true), (870, false)] {
            let mut g = Gauge::new();
            g.observe(0, Some(raw), true, gpio);
            assert_eq!(g.factory_display(0).supply, Supply::Charging);
            assert_eq!(g.factory_display(0).percent, g.factory_display(250).percent);
            g.observe(1000, Some(raw), true, gpio);
            assert_eq!(g.factory_display(1000).supply, Supply::Full);
            assert_eq!(g.factory_display(1000).percent, Some(100));
            assert_eq!(g.factory_display(3000), g.display(3000));
            g.observe(3001, None, false, false);
            assert_eq!(g.factory_display(3001), Battery::default());
        }
    }
}
