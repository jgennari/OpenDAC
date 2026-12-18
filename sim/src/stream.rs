//! Render one 10 ms stereo buffer at a time without allocation or locks.
use echolab::{
    SAMPLE_RATE,
    signal::{Generator, Signal},
};

pub const FRAMES: usize = SAMPLE_RATE as usize / 100;
pub type Block = [[i16; 2]; FRAMES];

pub struct Stream {
    generator: Generator,
    signal: Signal,
    age: u32,
    done: bool,
}

impl Stream {
    pub fn new(signal: Signal) -> Result<Self, &'static str> {
        Ok(Self {
            generator: Generator::new(signal).ok_or("Invalid signal")?,
            signal,
            age: 0,
            done: false,
        })
    }

    pub fn frequency(&self) -> u32 {
        use Signal::*;
        match self.signal {
            Sine(hz) | Square(hz) | Triangle(hz) | Saw(hz) => hz,
            _ => 0,
        }
    }

    // Every integer-Hz waveform repeats exactly after one second. Overlap
    // another generator at that point, while the old one is still at full
    // level. The new generator already has a linear 480-frame fade-in.
    fn replacement(&self, hz: u32) -> Option<Signal> {
        use Signal::*;
        if hz == self.frequency() && self.age < SAMPLE_RATE {
            return None;
        }
        match self.signal {
            Sine(_) => Some(Sine(hz)),
            Square(_) => Some(Square(hz)),
            Triangle(_) => Some(Triangle(hz)),
            Saw(_) => Some(Saw(hz)),
            _ => None,
        }
    }

    /// Returns false once the final block has been rendered.
    pub fn render(&mut self, out: &mut Block, hz: u32, stop: bool) -> bool {
        if self.done {
            out.fill([0; 2]);
            return false;
        }
        self.generator.render(out);
        if !stop
            && let Some(signal) = self.replacement(hz)
            && let Some(mut next) = Generator::new(signal)
        {
            let mut incoming = [[0; 2]; FRAMES];
            next.render(&mut incoming);
            for (i, (frame, new)) in out.iter_mut().zip(incoming).enumerate() {
                for (sample, other) in frame.iter_mut().zip(new) {
                    *sample = scale(*sample, FRAMES - i, FRAMES) + other;
                }
            }
            self.generator = next;
            self.signal = signal;
            self.age = 0;
        }
        for (i, frame) in out.iter_mut().enumerate() {
            for sample in frame {
                if stop {
                    *sample = scale(*sample, FRAMES - 1 - i, FRAMES - 1);
                }
                *sample /= 4;
            }
        }
        self.age += FRAMES as u32;
        self.done = stop || self.age >= self.signal.frames();
        !self.done
    }
}

fn scale(sample: i16, numerator: usize, denominator: usize) -> i16 {
    (i32::from(sample) * numerator as i32 / denominator as i32) as i16
}

/// Interleave clock domains using an integer phase accumulator so rate
/// conversion cannot drift over a finite track or bench sequence.
#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[derive(Default)]
pub(crate) struct Resampler {
    phase: u64,
    current: Option<[f32; 2]>,
    next: Option<[f32; 2]>,
    started: bool,
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
impl Resampler {
    pub(crate) fn frame(
        &mut self,
        source_rate: u32,
        output_rate: u32,
        mut source: impl FnMut() -> Option<[f32; 2]>,
    ) -> Option<[f32; 2]> {
        let output_rate = u64::from(output_rate);
        if !self.started {
            self.current = source();
            self.next = source();
            self.started = true;
        }
        while self.phase >= output_rate {
            self.phase -= output_rate;
            self.current = self.next;
            self.next = self.next.and_then(|_| source());
        }
        let current = self.current?;
        let next = self.next.unwrap_or(current);
        let mix = self.phase as f32 / output_rate as f32;
        self.phase += u64::from(source_rate);
        Some(std::array::from_fn(|ch| {
            current[ch] + (next[ch] - current[ch]) * mix
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Signal::*;

    fn bounded(block: &Block) {
        assert!(block.iter().flatten().all(|s| s.unsigned_abs() <= 819));
    }

    #[test]
    fn live_tones_loop_in_phase_and_crossfade_to_new_pitch() {
        for make in [Sine as fn(u32) -> Signal, Triangle, Square, Saw] {
            let mut stream = Stream::new(make(441)).unwrap();
            let mut original = Generator::new(make(441)).unwrap();
            let mut expected = [[0; 2]; FRAMES];
            let mut out = expected;
            for i in 0..301 {
                assert!(stream.render(&mut out, 441, false));
                bounded(&out);
                if i == 0 {
                    assert_eq!(out[0], [0; 2]);
                }
                if i < 101 {
                    original.render(&mut expected);
                    for (a, b) in out.iter().zip(expected) {
                        // Rounding at the overlap can cost one PCM count.
                        assert!(a[0].abs_diff(b[0] / 4) <= 1);
                        assert_eq!(a[0], a[1]);
                    }
                }
            }
            // A retune starts with the old voice and settles in one block.
            original.render(&mut expected);
            assert!(stream.render(&mut out, 1000, false));
            assert_eq!(out[0][0], expected[0][0] / 4);
            bounded(&out);
            let mut target = Generator::new(make(1000)).unwrap();
            target.render(&mut expected);
            target.render(&mut expected);
            assert!(stream.render(&mut out, 1000, false));
            assert_eq!(out, expected.map(|frame| frame.map(|s| s / 4)));
            for hz in [20, 20000, 999, 441] {
                assert!(stream.render(&mut out, hz, false));
                bounded(&out);
            }
            assert!(!stream.render(&mut out, 441, true));
            assert_ne!(out[0][0], 0);
            assert_eq!(out[FRAMES - 1], [0; 2]);
            assert!(!stream.render(&mut out, 440, false));
            assert_eq!(out, [[0; 2]; FRAMES]);
        }
    }

    #[test]
    fn finite_previews_match_shared_renderer_then_stay_silent() {
        for signal in [
            White, Pink, Brown, Linear, Log, Left, Right, InPhase, AntiPhase, BenchTest,
        ] {
            let mut stream = Stream::new(signal).unwrap();
            let mut original = Generator::new(signal).unwrap();
            let mut out = [[0; 2]; FRAMES];
            let mut expected = out;
            let blocks = signal.frames() as usize / FRAMES;
            for i in 0..blocks {
                assert_eq!(stream.render(&mut out, 0, false), i + 1 < blocks);
                bounded(&out);
                original.render(&mut expected);
                for (a, b) in out.iter().zip(expected) {
                    assert_eq!(*a, b.map(|s| s / 4));
                }
            }
            assert!(!stream.render(&mut out, 0, false));
            assert_eq!(out, [[0; 2]; FRAMES]);
        }
    }

    #[test]
    fn bench_stops_with_a_fade_and_stays_silent() {
        let mut stream = Stream::new(BenchTest).unwrap();
        let mut reference = Stream::new(BenchTest).unwrap();
        let mut out = [[0; 2]; FRAMES];
        let mut uncut = out;
        for _ in 0..3 {
            assert!(stream.render(&mut out, 440, false));
            assert!(reference.render(&mut uncut, 440, false));
        }
        assert!(!stream.render(&mut out, 1000, true));
        assert!(reference.render(&mut uncut, 440, false));
        assert_eq!(out[12][0], scale(uncut[12][0], FRAMES - 13, FRAMES - 1));
        assert_ne!(out[12][0], 0);
        assert_eq!(out[FRAMES - 1], [0; 2]);
        assert!(!stream.render(&mut out, 440, false));
        assert_eq!(out, [[0; 2]; FRAMES]);
    }
    #[test]
    fn resampling_preserves_stereo_duration_and_interpolates() {
        let samples = [[0.0, 1.0], [1.0, 0.0], [0.5, 0.5]];
        for (rate, expected) in [
            (24_000, vec![samples[0], samples[2]]),
            (48_000, samples.to_vec()),
            (
                96_000,
                vec![
                    samples[0],
                    [0.5, 0.5],
                    samples[1],
                    [0.75, 0.25],
                    samples[2],
                    samples[2],
                ],
            ),
        ] {
            let mut resampler = Resampler::default();
            let mut input = samples.into_iter();
            let actual: Vec<_> =
                std::iter::from_fn(|| resampler.frame(48_000, rate, || input.next())).collect();
            assert_eq!(actual, expected);
        }
    }
}
