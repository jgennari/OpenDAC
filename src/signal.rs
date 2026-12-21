//! Deterministic test signals in signed 16-bit PCM at 48 kHz.

use crate::{SAMPLE_RATE, Tone, sine_point};

mod bench;
mod live;
pub use bench::{BENCH_DURATION_MS, bench_stage_label};
use bench::{BENCH_FRAMES, STAGES};
pub use live::Live;

const PEAK: i32 = 3277;
const FADE_FRAMES: u32 = SAMPLE_RATE / 100;
const CHECK_HZ: u32 = 1000;
const MIN_HZ: u32 = 20;
const MAX_HZ: u32 = 20_000;
const HZ_SCALE: u64 = 1 << 24;
const SWEEP_LAST: u32 = 10 * SAMPLE_RATE - 1;
const SWEEP_SPAN: u64 = (MAX_HZ - MIN_HZ) as u64 * HZ_SCALE;
const LINEAR_STEP: u64 = SWEEP_SPAN / SWEEP_LAST as u64;
const LINEAR_REMAINDER: u32 = (SWEEP_SPAN % SWEEP_LAST as u64) as u32;
const PINK_ROWS: usize = 11;

/// A finite test signal. Oscillator frequencies are in hertz.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Signal {
    Sine(u32),
    Square(u32),
    Triangle(u32),
    Saw(u32),
    White,
    Pink,
    Brown,
    Linear,
    Log,
    Left,
    Right,
    InPhase,
    AntiPhase,
    BenchTest,
}

impl Signal {
    /// Duration in frames at 48 kHz.
    pub fn frames(self) -> u32 {
        match self {
            Self::BenchTest => BENCH_FRAMES,
            Self::Linear | Self::Log => 10 * SAMPLE_RATE,
            _ => 2 * SAMPLE_RATE,
        }
    }

    /// Number of source channels. The generator duplicates mono into stereo.
    pub fn channels(self) -> u16 {
        match self {
            Self::BenchTest => 2,
            Self::Left | Self::Right | Self::InPhase | Self::AntiPhase => 2,
            _ => 1,
        }
    }
}

/// An allocation-free renderer. Each new generator starts at the same phase
/// and uses the same noise seed, independent of render block size.
pub struct Generator {
    signal: Signal,
    bench_stage: Option<usize>,
    frame: u32,
    sweep_phase: u32,
    tone: Tone,
    log_hz: u64,
    linear_hz: u64,
    linear_remainder: u32,
    random: u32,
    pink_rows: [i32; PINK_ROWS],
    pink_sum: i32,
    brown: i32,
}

impl Generator {
    /// Returns `None` for oscillator frequencies outside 20–20,000 Hz.
    pub fn new(signal: Signal) -> Option<Self> {
        if signal == Signal::BenchTest {
            return Some(Self::start_stage(0));
        }
        Self::new_signal(signal)
    }

    fn start_stage(index: usize) -> Self {
        let mut generator = Self::new_signal(STAGES[index].signal).unwrap();
        generator.bench_stage = Some(index);
        generator
    }

    fn new_signal(signal: Signal) -> Option<Self> {
        let hz = match signal {
            Signal::Sine(hz) | Signal::Square(hz) | Signal::Triangle(hz) | Signal::Saw(hz) => hz,
            _ => CHECK_HZ,
        };
        let mut generator = Self {
            signal,
            bench_stage: None,
            frame: 0,
            sweep_phase: 0,
            tone: Tone::new(hz)?,
            log_hz: u64::from(MIN_HZ) * HZ_SCALE,
            linear_hz: u64::from(MIN_HZ) * HZ_SCALE,
            linear_remainder: 0,
            random: 0x91e1_0da5,
            pink_rows: [0; PINK_ROWS],
            pink_sum: 0,
            brown: 0,
        };
        if signal == Signal::Pink {
            for row in 0..PINK_ROWS {
                let sample = generator.noise();
                generator.pink_rows[row] = sample;
                generator.pink_sum += sample;
            }
        }
        Some(generator)
    }

    /// Fills stereo frames, applying a 10 ms fade at each end and zero-padding
    /// any part of the buffer beyond the signal.
    pub fn render(&mut self, out: &mut [[i16; 2]]) {
        for frame in out {
            *frame = self
                .next_frame(Some(self.signal.frames()))
                .map(|sample| sample as i16);
        }
    }

    fn next_frame(&mut self, mut total: Option<u32>) -> [i32; 2] {
        if let Some(index) = self.bench_stage {
            let Some(stage) = STAGES.get(index) else {
                return [0; 2];
            };
            if self.frame == stage.frames {
                let next = index + 1;
                if next == STAGES.len() {
                    self.bench_stage = Some(next);
                    return [0; 2];
                }
                *self = Self::start_stage(next);
            }
            total = Some(STAGES[self.bench_stage.unwrap()].frames);
        }
        let last = total.map_or(u32::MAX, |frames| frames - 1);
        if self.frame > last {
            return [0; 2];
        }
        let sample = self.sample(last);
        // Live playback applies its own startup ramp for sustained signals.
        let sample = if total.is_some() {
            let gain = self.frame.min(last - self.frame).min(FADE_FRAMES);
            sample * gain as i32 / FADE_FRAMES as i32
        } else {
            sample
        };
        self.frame = self.frame.saturating_add(1);
        match self.signal {
            Signal::Left => [sample, 0],
            Signal::Right => [0, sample],
            Signal::AntiPhase => [sample, -sample],
            _ => [sample, sample],
        }
    }

    fn sample(&mut self, last: u32) -> i32 {
        let phase = self.sweep_phase;
        // Maintain both sweep cursors so changing ramp shape preserves time.
        let log_hz = self.log_hz;
        let linear_hz = self.linear_hz;
        if matches!(self.signal, Signal::Linear | Signal::Log) {
            // Carry the remainder to reproduce the reference quotient without
            // a software 64-bit division on every 48 kHz sample.
            self.linear_hz += LINEAR_STEP;
            self.linear_remainder += LINEAR_REMAINDER;
            if self.linear_remainder >= SWEEP_LAST {
                self.linear_remainder -= SWEEP_LAST;
                self.linear_hz += 1;
            }
            // Q40 increment for a ratio of 1000^(1 / (480000 - 1)).
            self.log_hz += (log_hz * 15_823_391 + (1 << 39)) >> 40;
        }
        let step = match self.signal {
            Signal::Linear => phase_step(linear_hz),
            Signal::Log => {
                let hz = if self.frame == last {
                    u64::from(MAX_HZ) * HZ_SCALE
                } else {
                    log_hz
                };
                phase_step(hz)
            }
            Signal::White => return self.noise() * PEAK / 32_768,
            Signal::Pink => return self.pink(),
            Signal::Brown => return self.brown(),
            Signal::Square(_) | Signal::Triangle(_) | Signal::Saw(_) => return self.wave(),
            _ => return i32::from(self.tone.next_sample()),
        };
        self.sweep_phase = phase.wrapping_add(step);
        sine(phase)
    }

    fn wave(&mut self) -> i32 {
        let phase = self.tone.advance() as i32;
        let hz = self.tone.hz as i32;
        const CYCLE: i32 = SAMPLE_RATE as i32;

        match self.signal {
            Signal::Square(_) => {
                let level = if phase < CYCLE / 2 { PEAK } else { -PEAK };
                level + edge(phase, hz) - edge((phase + CYCLE / 2) % CYCLE, hz)
            }
            Signal::Triangle(_) => {
                let shifted = (phase + CYCLE / 4) % CYCLE;
                (CYCLE / 4 - (shifted - CYCLE / 2).abs()) * PEAK / (CYCLE / 4)
            }
            Signal::Saw(_) => (2 * phase - CYCLE) * PEAK / CYCLE - edge(phase, hz),
            _ => unreachable!(),
        }
    }

    // xorshift32 with a nonzero fixed seed and a signed 16-bit output.
    fn noise(&mut self) -> i32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        (self.random >> 16) as i32 - 32_768
    }

    fn pink(&mut self) -> i32 {
        // Change one Voss–McCartney row per frame. The extra white row
        // restores energy near Nyquist.
        let row = (self.frame + 1).trailing_zeros() as usize;
        if row < PINK_ROWS {
            let sample = self.noise();
            self.pink_sum += sample - self.pink_rows[row];
            self.pink_rows[row] = sample;
        }
        (self.pink_sum + self.noise()) / 128
    }

    fn brown(&mut self) -> i32 {
        // Leaky integration gives a -6 dB/octave slope above the ~15 Hz
        // corner. A smooth bounded transfer keeps transient peaks in range.
        self.brown += self.noise() - self.brown / 512;
        let sample = self.brown / 256;
        sample * PEAK / (PEAK + sample.abs())
    }
}

fn phase_step(hz: u64) -> u32 {
    // (256 * hz + 24_000) / 48_000 == (2 * hz + 187) / 375.
    // Split the latter dividend into two digits for hardware u32 division.
    let numerator = hz * 2 + 187;
    let high = (numerator >> 16) as u32;
    let low = numerator as u32 & 0xffff;
    ((high / 375) << 16) + (((high % 375) << 16) + low) / 375
}

fn sine(phase: u32) -> i32 {
    let index = phase >> 22;
    let fraction = ((phase >> 10) & 4095) as i32;
    let a = i32::from(sine_point(index));
    let b = i32::from(sine_point(index + 1));
    a + (b - a) * fraction / 4096
}

// Two-sample polynomial band-limited step correction (polyBLEP).
// At a discontinuity the sample takes the midpoint of the two levels.
fn edge(phase: i32, hz: i32) -> i32 {
    let distance = phase.min(SAMPLE_RATE as i32 - phase);
    if distance >= hz {
        return 0;
    }
    let remaining = hz - distance;
    let correction = (PEAK * remaining / hz) * remaining / hz;
    if phase < hz { -correction } else { correction }
}
