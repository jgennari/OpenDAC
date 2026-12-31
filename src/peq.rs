//! Shared, fixed-point parametric EQ profiles.

pub mod dsp;
pub mod import;

use core::ops::RangeInclusive;

const HZ: RangeInclusive<i32> = 20..=20_000;
const GAIN: RangeInclusive<i32> = -120..=120;
const Q: RangeInclusive<i32> = 10..=1000;
const PREAMP: RangeInclusive<i32> = -240..=120;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Peak,
    LowShelf,
    HighShelf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Band {
    pub enabled: bool,
    pub kind: Kind,
    pub hz: u16,
    /// Gain in tenths of a decibel.
    pub gain: i16,
    /// Q in hundredths.
    pub q: u16,
}

impl Band {
    pub const NEUTRAL: Self = Self {
        enabled: false,
        kind: Kind::Peak,
        hz: 1000,
        gain: 0,
        q: 100,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Profile {
    pub bands: [Band; 10],
    /// Preamp in tenths of a decibel.
    pub preamp: i16,
}

impl Profile {
    pub const FLAT: Self = Self {
        bands: [Band::NEUTRAL; 10],
        preamp: 0,
    };

    /// Check stored values and strict Nyquist at the output rate, including disabled slots.
    pub fn valid(&self, rate: u32) -> bool {
        PREAMP.contains(&i32::from(self.preamp)) && self.bands.iter().all(|band| band.valid(rate))
    }
}

impl Band {
    fn valid(&self, rate: u32) -> bool {
        HZ.contains(&i32::from(self.hz))
            && self.below_nyquist(rate)
            && GAIN.contains(&i32::from(self.gain))
            && Q.contains(&i32::from(self.q))
    }

    fn below_nyquist(&self, rate: u32) -> bool {
        u32::from(self.hz) * 2 < rate
    }
}

pub const NAMES: [&str; 7] = [
    "Flat",
    "Bass Boost",
    "Bass Reduction",
    "Vocal",
    "Treble Reduction",
    "Warm",
    "V-Shaped",
];

const fn band(kind: Kind, hz: u16, gain: i16, q: u16) -> Band {
    Band {
        enabled: true,
        kind,
        hz,
        gain,
        q,
    }
}

/// Get the profile corresponding to an entry in [`NAMES`]. Other indices return Flat.
pub fn builtin(index: usize) -> Profile {
    use Kind::{HighShelf, LowShelf, Peak};

    let mut profile = Profile::FLAT;
    let (first, second, preamp) = match index {
        1 => (band(LowShelf, 120, 40, 70), Band::NEUTRAL, -50),
        2 => (band(LowShelf, 120, -40, 70), Band::NEUTRAL, 0),
        3 => (band(Peak, 1800, 30, 100), Band::NEUTRAL, -40),
        4 => (band(HighShelf, 4500, -40, 70), Band::NEUTRAL, 0),
        5 => (
            band(LowShelf, 180, 25, 70),
            band(HighShelf, 4500, -20, 70),
            -35,
        ),
        6 => (
            band(LowShelf, 120, 40, 70),
            band(HighShelf, 4500, 35, 70),
            -85,
        ),
        _ => return profile,
    };
    profile.bands[0] = first;
    profile.bands[1] = second;
    profile.preamp = preamp;
    profile
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_all_fields_and_disabled_slots() {
        let mut profile = Profile::FLAT;
        profile.bands[9].hz = 20_000;
        assert!(profile.valid(40_001));
        assert!(!profile.valid(40_000));

        for band in [
            Band {
                hz: 19,
                ..Band::NEUTRAL
            },
            Band {
                hz: 20_001,
                ..Band::NEUTRAL
            },
            Band {
                gain: -121,
                ..Band::NEUTRAL
            },
            Band {
                gain: 121,
                ..Band::NEUTRAL
            },
            Band {
                q: 9,
                ..Band::NEUTRAL
            },
            Band {
                q: 1001,
                ..Band::NEUTRAL
            },
        ] {
            profile.bands[9] = band;
            assert!(!profile.valid(48_000));
        }

        profile.bands[9] = Band::NEUTRAL;
        for (preamp, valid) in [(-241, false), (-240, true), (120, true), (121, false)] {
            profile.preamp = preamp;
            assert_eq!(profile.valid(48_000), valid);
        }
    }

    #[test]
    fn builtins_use_supported_values() {
        assert_eq!(builtin(0), Profile::FLAT);
        assert_eq!(builtin(NAMES.len()), Profile::FLAT);
        for index in 1..NAMES.len() {
            let profile = builtin(index);
            assert_ne!(profile, Profile::FLAT);
            for rate in [44_100, 48_000, 88_200, 96_000] {
                assert!(profile.valid(rate));
            }
        }
    }
}
