use crate::SAMPLE_RATE;
pub use crate::bench::sequence::DURATION_MS as BENCH_DURATION_MS;
pub(super) use crate::bench::sequence::STAGES;
use crate::bench::sequence::stage_at;

pub(super) const BENCH_FRAMES: u32 = BENCH_DURATION_MS * (SAMPLE_RATE / 1000);

/// Current stage label at the given elapsed playback time.
pub fn bench_stage_label(elapsed_ms: u32) -> Option<&'static [u8]> {
    stage_at(elapsed_ms).map(|(_, label)| label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::{Generator, Signal::*};

    #[test]
    fn schedule_covers_all_signals_and_stereo_and_reports_each_boundary() {
        let expected = [
            Left,
            Right,
            InPhase,
            AntiPhase,
            Sine(1000),
            Square(440),
            Triangle(440),
            Saw(440),
            White,
            Pink,
            Brown,
            Sine(440),
            Linear,
            Log,
        ];
        assert_eq!(STAGES.len(), expected.len());
        assert_eq!(BenchTest.frames(), 1_440_000);
        assert_eq!(BenchTest.channels(), 2);
        let mut elapsed = 0;
        for (stage, signal) in STAGES.iter().zip(expected) {
            assert_eq!(stage.signal, signal);
            let millis = stage.frames / (SAMPLE_RATE / 1000);
            assert_eq!(bench_stage_label(elapsed), Some(stage.label));
            elapsed += millis;
            assert_eq!(bench_stage_label(elapsed - 1), Some(stage.label));
            if matches!(signal, Linear | Log) {
                assert_eq!(stage.frames, signal.frames());
            }
        }
        assert_eq!(elapsed, BENCH_DURATION_MS);
        assert_eq!(bench_stage_label(elapsed), None);
        assert_eq!(bench_stage_label(u32::MAX), None);
    }

    #[test]
    fn renders_identical_pcm_across_stage_boundaries_and_full_sweeps() {
        let mut bench = Generator::new(BenchTest).unwrap();
        let mut aligned = Generator::new(BenchTest).unwrap();
        let mut actual = [[0; 2]; 577];
        let mut expected = [[0; 2]; 480];
        let mut single = [[0; 2]; 480];
        let mut buffered = &actual[..0];
        for stage in STAGES {
            let mut reference = Generator::new(stage.signal).unwrap();
            let mut audible = false;
            for (i, offset) in (0..stage.frames).step_by(expected.len()).enumerate() {
                let count = (stage.frames - offset).min(expected.len() as u32) as usize;
                aligned.render(&mut expected[..count]);
                reference.render(&mut single[..count]);
                if stage.frames == stage.signal.frames() || offset + (count as u32) < stage.frames {
                    assert_eq!(expected[..count], single[..count]);
                }
                if i == 0 {
                    assert_eq!(expected[0], [0; 2]);
                }
                if offset + count as u32 == stage.frames {
                    assert_eq!(expected[count - 1], [0; 2]);
                }
                for frame in &expected[..count] {
                    if buffered.is_empty() {
                        bench.render(&mut actual);
                        buffered = &actual;
                    }
                    assert_eq!(*frame, buffered[0]);
                    buffered = &buffered[1..];
                    audible |= *frame != [0; 2];
                    assert!(frame.iter().all(|s| s.unsigned_abs() <= 3277));
                }
            }
            assert!(audible, "{:?}", stage.signal);
        }
        assert!(!buffered.is_empty());
        assert!(buffered.iter().all(|frame| *frame == [0; 2]));
        bench.render(&mut actual);
        assert_eq!(actual, [[0; 2]; 577]);
    }
}
