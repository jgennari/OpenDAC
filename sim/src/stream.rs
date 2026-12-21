//! Host PCM buffer format and sample-rate conversion.
use opendac::SAMPLE_RATE;

pub const FRAMES: usize = SAMPLE_RATE as usize / 100;
pub type Block = [[i16; 2]; FRAMES];

/// Interleave clock domains using an integer phase accumulator so rate
/// conversion preserves timing across host callback boundaries.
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
