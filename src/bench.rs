//! A single, bounded scope run. A playlist can contain multiple plans, each
//! independently validated before it can reach a physical output.
pub mod device;
pub mod edit_wire;
pub mod local;
pub mod matrix;
pub mod render;
#[cfg(any(feature = "bench-test", test))]
pub mod sequence;
pub mod transition;
pub mod wire;

pub const MAX_CASES: usize = 6;
pub const MAX_MS: u16 = 2000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Wave {
    Silence = 0,
    Sine,
    Square,
    Triangle,
    Saw,
    White,
    Pink,
    Brown,
    Linear,
    Log,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Route {
    Stereo = 0,
    Left,
    Right,
    Anti,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Case {
    pub wave: Wave,
    pub route: Route,
    pub hz: u16,
    /// Positive dB. The first 18 dB are applied by the codec. Additional
    /// attenuation is digital, relative to the quarter-scale reference.
    pub attenuation: u8,
    pub ms: u16,
}

impl Case {
    pub const REFERENCE: Self = Self {
        wave: Wave::Sine,
        route: Route::Stereo,
        hz: 1000,
        attenuation: 18,
        ms: MAX_MS,
    };
    pub fn valid(self) -> bool {
        (20..=20000).contains(&self.hz)
            && (18..=60).contains(&self.attenuation)
            && (25..=MAX_MS).contains(&self.ms)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan {
    slots: [Case; MAX_CASES],
    count: u8,
    gap: u16,
    duration: u16,
}

impl Plan {
    pub fn new(cases: &[Case], gap_ms: u16) -> Option<Self> {
        if cases.is_empty() || cases.len() > MAX_CASES || gap_ms > 500 {
            return None;
        }
        let mut slots = [Case::REFERENCE; MAX_CASES];
        // Even six maximum cases and five gaps fit in u16.
        let mut duration = gap_ms * (cases.len() as u16 - 1);
        for (slot, &case) in slots.iter_mut().zip(cases) {
            if !case.valid() {
                return None;
            }
            *slot = case;
            duration += case.ms;
        }
        (duration <= MAX_MS).then_some(Self {
            slots,
            count: cases.len() as u8,
            gap: gap_ms,
            duration,
        })
    }
    pub fn cases(&self) -> &[Case] {
        &self.slots[..self.count as usize]
    }
    pub fn gap_ms(&self) -> u16 {
        self.gap
    }
    pub fn frames(&self) -> u32 {
        self.duration as u32 * (crate::SAMPLE_RATE / 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn time_budget_includes_silence() {
        let short = Case {
            ms: 250,
            ..Case::REFERENCE
        };
        assert_eq!(Plan::new(&[short; 6], 100).unwrap().frames(), 96000);
        assert!(Plan::new(&[short; 6], 101).is_none());
        assert!(Plan::new(&[short; 7], 0).is_none());
        assert!(Plan::new(&[], 0).is_none());
        assert!(Plan::new(&[short], 501).is_none());
        for bad in [
            Case { hz: 19, ..short },
            Case { hz: 20001, ..short },
            Case {
                attenuation: 17,
                ..short
            },
            Case {
                attenuation: 61,
                ..short
            },
            Case { ms: 24, ..short },
            Case {
                ms: u16::MAX,
                ..short
            },
        ] {
            assert!(Plan::new(&[short, bad], 0).is_none());
        }
    }
}
