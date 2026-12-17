//! Allocation-free 48 kHz stereo PCM for the scope output path.

use super::{Case, Plan, Route, Wave};
use crate::SAMPLE_RATE;

const FRAMES_PER_MS: u32 = SAMPLE_RATE / 1000;
const RAMP: u32 = 512;
const PEAK: i32 = 1 << 20;
const PHASE_UNIT: u32 = 1 << 24;
const CYCLE: u32 = 48 * PHASE_UNIT;
const HALF: u32 = CYCLE / 2;
const QUARTER: u32 = CYCLE / 4;
const PINK_ROWS: usize = 11;

// First quarter of the scope_burst table, with a duplicate for interpolation
// at the peak. 1 kHz advances by exactly one table entry per frame.
const SINE: [i32; 14] = [
    0, 136867, 271391, 401273, 524288, 638333, 741455, 831891, 908093, 968758, 1012847, 1039605,
    1048576, 1048576,
];

// Q16 voltage multipliers for 1, 2, 4, 8, 16 and 32 dB reductions.
const LEVELS: [u16; 6] = [58409, 52057, 41350, 26090, 10387, 1646];

/// Renders an entire validated plan. Each case starts at phase zero with a
/// fresh deterministic noise state. Output uses signed 32-bit I²S slots.
pub struct Renderer {
    plan: Plan,
    sent: u32,
    case_index: usize,
    wave: Wave,
    route: Route,
    level: i32,
    frame: u32,
    case_frames: u32,
    gap_left: u32,
    phase: u32,
    step: u32,
    // Integer increment for linear sweeps, Q32 relative increment for log.
    step_delta: u32,
    step_remainder: u32,
    step_error: u32,
    random: u32,
    noise_sum: i32,
    pink_rows: [i32; PINK_ROWS],
}

impl Renderer {
    pub fn new(plan: Plan) -> Self {
        let mut renderer = Self {
            plan,
            sent: 0,
            case_index: 0,
            wave: Wave::Silence,
            route: Route::Stereo,
            level: 0,
            frame: 0,
            case_frames: 0,
            gap_left: 0,
            phase: 0,
            step: 0,
            step_delta: 0,
            step_remainder: 0,
            step_error: 0,
            random: 0,
            noise_sum: 0,
            pink_rows: [0; PINK_ROWS],
        };
        renderer.load_case();
        renderer
    }

    /// Reuse the foreground renderer between muted plans.
    pub fn restart(&mut self, plan: Plan) {
        self.plan = plan;
        self.case_index = 0;
        self.sent = 0;
        self.load_case();
    }

    fn load_case(&mut self) {
        let case = self.plan.cases()[self.case_index];
        self.set_voice(case);
        self.frame = 0;
        self.case_frames = u32::from(case.ms) * FRAMES_PER_MS;
        self.gap_left = u32::from(self.plan.gap_ms()) * FRAMES_PER_MS;
        self.phase = 0;
        self.step = 0;
        match self.wave {
            Wave::Linear => {
                let span = phase_step(20_000) - phase_step(20);
                let intervals = self.case_frames - 1;
                self.step = phase_step(20);
                self.step_delta = span / intervals;
                self.step_remainder = span % intervals;
                self.step_error = 0;
            }
            Wave::Log => {
                self.step = phase_step(20);
                self.step_delta = log_delta(self.case_frames - 1);
            }
            Wave::White | Wave::Pink | Wave::Brown => {
                self.random = 0x91e1_0da5;
                self.noise_sum = 0;
                if self.wave == Wave::Pink {
                    for row in 0..PINK_ROWS {
                        let sample = self.noise();
                        self.pink_rows[row] = sample;
                        self.noise_sum += sample;
                    }
                }
            }
            Wave::Silence => {}
            _ => self.step = phase_step(u32::from(case.hz)),
        }
    }

    /// Update a validated periodic oscillator while keeping its current phase
    /// and position in the case envelope.
    pub(super) fn edit_oscillator(&mut self, case: Case) {
        self.set_voice(case);
        self.step = phase_step(u32::from(case.hz));
    }

    fn set_voice(&mut self, case: Case) {
        self.wave = case.wave;
        self.route = case.route;
        let mut attenuation = case.attenuation - 18;
        let mut level = 1 << 15;
        for factor in LEVELS {
            if attenuation & 1 != 0 {
                level = (level * i32::from(factor) + (1 << 15)) >> 16;
            }
            attenuation >>= 1;
        }
        self.level = level;
    }

    /// Returns the next stereo frame, including inter-case silence.
    pub fn next_frame(&mut self) -> Option<[i32; 2]> {
        if self.frame == self.case_frames {
            if self.sent == self.plan.frames() {
                return None;
            }
            if self.gap_left != 0 {
                self.gap_left -= 1;
                self.sent += 1;
                return Some([0, 0]);
            }
            self.case_index += 1;
            self.load_case();
        }

        // Use the same envelope as scope_burst, with zero at the frame just
        // after the case. The playback path owns the final FIFO zero flush.
        let gain = self.frame.min(self.case_frames - self.frame).min(RAMP);
        let sample = self.sample() * gain as i32;
        let sample = ((i64::from(sample) * i64::from(self.level)) >> 15) as i32;
        self.frame += 1;
        self.sent += 1;
        Some(match self.route {
            Route::Stereo => [sample, sample],
            Route::Left => [sample, 0],
            Route::Right => [0, sample],
            Route::Anti => [sample, -sample],
        })
    }

    /// Number of frames returned so far, including gaps.
    pub fn frames_sent(&self) -> u32 {
        self.sent
    }

    fn sample(&mut self) -> i32 {
        let phase = self.phase;
        let step = self.step;
        let next = phase + step;
        self.phase = if next >= CYCLE { next - CYCLE } else { next };
        match self.wave {
            Wave::Silence => 0,
            Wave::White => self.noise() << 5,
            Wave::Pink => {
                // Voss–McCartney noise with a white component near Nyquist.
                let row = (self.frame + 1).trailing_zeros() as usize;
                if row < PINK_ROWS {
                    let sample = self.noise();
                    self.noise_sum += sample - self.pink_rows[row];
                    self.pink_rows[row] = sample;
                }
                (self.noise_sum + self.noise()) * 8 / 3
            }
            Wave::Brown => {
                // Leaky integration with a corner near 15 Hz, then soft
                // compression. The accumulator stays within signed 25 bits.
                self.noise_sum += self.noise() - self.noise_sum / 512;
                let sample = self.noise_sum / 256;
                (sample * (1 << 14) / (3277 + sample.abs())) << 6
            }
            Wave::Linear => {
                self.step += self.step_delta;
                self.step_error += self.step_remainder;
                let intervals = self.case_frames - 1;
                if self.step_error >= intervals {
                    self.step += 1;
                    self.step_error -= intervals;
                }
                sine(phase)
            }
            Wave::Log => {
                self.step +=
                    ((u64::from(step) * u64::from(self.step_delta) + (1 << 31)) >> 32) as u32;
                sine(phase)
            }
            Wave::Square => {
                let opposite = if phase < HALF {
                    phase + HALF
                } else {
                    phase - HALF
                };
                let level = if phase < HALF { PEAK } else { -PEAK };
                level + edge(phase, step) - edge(opposite, step)
            }
            Wave::Triangle => {
                let folded = if phase < QUARTER {
                    phase as i32
                } else if phase < HALF + QUARTER {
                    HALF as i32 - phase as i32
                } else {
                    phase as i32 - CYCLE as i32
                };
                (folded >> 6) / 3
            }
            Wave::Saw => ((phase >> 7) / 3) as i32 - PEAK - edge(phase, step),
            Wave::Sine => sine(phase),
        }
    }

    fn noise(&mut self) -> i32 {
        let mut bits = self.random;
        bits ^= bits << 13;
        bits ^= bits >> 17;
        bits ^= bits << 5;
        self.random = bits;
        (bits >> 16) as i32 - 32_768
    }
}

const fn phase_step(hz: u32) -> u32 {
    // Rounded hz * 2^24 / 1000, split to stay within 32 bits.
    (hz / 1000) * PHASE_UNIT + (((hz % 1000) << 21) + 62) / 125
}

fn log_delta(intervals: u32) -> u32 {
    // x = ln(1000) / intervals in Q32. Divide in two pieces to avoid
    // a software 64-bit division on Thumb.
    const LN_1000: u64 = 29_668_583_012;
    let coarse = (LN_1000 >> 4) as u32;
    let fine = ((coarse % intervals) << 4) | (LN_1000 as u32 & 15);
    let x = u64::from((coarse / intervals) * 16 + (fine + intervals / 2) / intervals);
    // exp(x) - 1. Even the shortest case has x < 0.006.
    let quadratic = (x * x + (1 << 32)) >> 33;
    (x + quadratic) as u32
}

fn sine(phase: u32) -> i32 {
    let negative = phase >= HALF;
    let half_phase = if negative { phase - HALF } else { phase };
    let folded = half_phase.min(HALF - half_phase);
    let index = (folded >> 24) as usize;
    let fraction = ((folded >> 12) & 4095) as i32;
    let a = SINE[index];
    let sample = a + (((SINE[index + 1] - a) * fraction) >> 12);
    if negative { -sample } else { sample }
}

// Two-sample polyBLEP correction for saw and square discontinuities. A Q10
// fraction keeps both the distance calculation and its square in 32 bits.
fn edge(phase: u32, step: u32) -> i32 {
    let distance = phase.min(CYCLE - phase);
    if distance >= step {
        return 0;
    }
    let remaining = ((step - distance) >> 10) << 10;
    let correction = (remaining / (step >> 10)) as i32;
    let correction = correction * correction;
    if phase < step {
        -correction
    } else {
        correction
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Case;

    fn single(case: Case) -> Renderer {
        Renderer::new(Plan::new(&[case], 0).unwrap())
    }

    #[test]
    fn reference_matches_scope_burst_word_for_word() {
        let cycle = [
            0, 136867, 271391, 401273, 524288, 638333, 741455, 831891, 908093, 968758, 1012847,
            1039605, 1048576, 1039605, 1012847, 968758, 908093, 831891, 741455, 638333, 524288,
            401273, 271391, 136867, 0, -136867, -271391, -401273, -524288, -638333, -741455,
            -831891, -908093, -968758, -1012847, -1039605, -1048576, -1039605, -1012847, -968758,
            -908093, -831891, -741455, -638333, -524288, -401273, -271391, -136867,
        ];
        let mut renderer = single(Case::REFERENCE);
        let frames = 96_000;
        for frame in 0..frames {
            let sample = cycle[frame % 48] * frame.min(frames - frame).min(512) as i32;
            assert_eq!(renderer.next_frame(), Some([sample; 2]));
        }
        assert_eq!(renderer.next_frame(), None);
        assert_eq!(renderer.next_frame(), None);
        assert_eq!(renderer.frames_sent(), frames as u32);
    }

    #[test]
    fn cases_reset_and_include_only_the_requested_gaps() {
        let first = Case {
            wave: Wave::Pink,
            route: Route::Left,
            ms: 25,
            ..Case::REFERENCE
        };
        let second = Case {
            route: Route::Right,
            ..first
        };
        let third = Case {
            route: Route::Anti,
            ..first
        };
        for gap in [0, 11] {
            let plan = Plan::new(&[first, second, third], gap).unwrap();
            let mut renderer = Renderer::new(plan);
            for route in [Route::Left, Route::Right, Route::Anti] {
                let mut standalone = single(first);
                while let Some([sample, 0]) = standalone.next_frame() {
                    let expected = match route {
                        Route::Left => [sample, 0],
                        Route::Right => [0, sample],
                        Route::Anti => [sample, -sample],
                        _ => unreachable!(),
                    };
                    assert_eq!(renderer.next_frame(), Some(expected));
                }
                if route != Route::Anti {
                    for _ in 0..u32::from(gap) * FRAMES_PER_MS {
                        assert_eq!(renderer.next_frame(), Some([0, 0]));
                    }
                }
            }
            assert_eq!(renderer.frame, 1200);
            assert_eq!(renderer.frames_sent(), plan.frames());
            assert_eq!(renderer.next_frame(), None);
        }
    }

    #[test]
    fn all_waves_are_deterministic_ramped_and_bounded() {
        for wave in [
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
        ] {
            for hz in [20, 997, 11_999, 12_001, 20_000] {
                let case = Case {
                    wave,
                    hz,
                    ms: 25,
                    ..Case::REFERENCE
                };
                let mut renderer = single(case);
                let mut repeat = single(case);
                let mut highest = 0;
                for frame in 0..1200 {
                    let output = renderer.next_frame().unwrap();
                    assert_eq!(Some(output), repeat.next_frame(), "{wave:?} at {hz} Hz");
                    assert_eq!(output[0], output[1]);
                    let limit = PEAK * frame.min(1200 - frame).min(512);
                    assert!(output[0].abs() <= limit, "{wave:?} at {hz} Hz");
                    highest = highest.max(output[0].abs());
                    assert_eq!(renderer.frames_sent(), frame as u32 + 1);
                }
                assert_eq!(highest == 0, wave == Wave::Silence);
                assert_eq!(renderer.next_frame(), None);
            }
        }
    }

    #[test]
    fn levels_match_requested_attenuation() {
        for attenuation in 18..=60 {
            let mut renderer = single(Case {
                attenuation,
                ms: 25,
                ..Case::REFERENCE
            });
            // First positive crest following the 512-frame ramp.
            let peak_frame = 540;
            for _ in 0..peak_frame {
                renderer.next_frame();
            }
            let [sample, _] = renderer.next_frame().unwrap();
            let ratio = f64::from(sample) / f64::from(1 << 29);
            let measured = 18.0 - 20.0 * ratio.log10();
            assert!((measured - f64::from(attenuation)).abs() < 0.02);
        }
    }

    #[test]
    fn sweeps_track_20_hz_to_20_khz_over_the_case() {
        for wave in [Wave::Linear, Wave::Log] {
            for ms in [25, 77, 1000, 2000] {
                // Sweeps derive their endpoint frequencies from the wave.
                let mut renderer = single(Case {
                    wave,
                    ms,
                    hz: 452,
                    ..Case::REFERENCE
                });
                let last = renderer.case_frames - 1;
                for frame in 0..=last {
                    let fraction = f64::from(frame) / f64::from(last);
                    let expected = if wave == Wave::Linear {
                        20.0 + 19_980.0 * fraction
                    } else {
                        20.0 * 1000.0_f64.powf(fraction)
                    };
                    let hz = f64::from(renderer.step) * 1000.0 / f64::from(PHASE_UNIT);
                    assert!(
                        (hz / expected - 1.0).abs() < 0.001,
                        "{wave:?} {ms} ms: {hz} vs {expected}"
                    );
                    renderer.next_frame().unwrap();
                }
            }
        }
    }
}
