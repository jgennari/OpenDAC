use echolab::SAMPLE_RATE;
use echolab::signal::{Generator, Signal};

const SIGNALS: [Signal; 13] = [
    Signal::Sine(1000),
    Signal::Square(1000),
    Signal::Triangle(1000),
    Signal::Saw(1000),
    Signal::White,
    Signal::Pink,
    Signal::Brown,
    Signal::Linear,
    Signal::Log,
    Signal::Left,
    Signal::Right,
    Signal::InPhase,
    Signal::AntiPhase,
];

fn render(signal: Signal) -> Vec<[i16; 2]> {
    let mut frames = vec![[0; 2]; signal.frames() as usize];
    Generator::new(signal).unwrap().render(&mut frames);
    frames
}

#[test]
fn metadata_and_oscillator_range() {
    for signal in SIGNALS {
        assert_eq!(
            signal.frames(),
            match signal {
                Signal::Linear | Signal::Log => 480_000,
                _ => 96_000,
            }
        );
        assert_eq!(
            signal.channels(),
            match signal {
                Signal::Left | Signal::Right | Signal::InPhase | Signal::AntiPhase => 2,
                _ => 1,
            }
        );
    }
    for waveform in [Signal::Sine, Signal::Square, Signal::Triangle, Signal::Saw] {
        for hz in [0, 19, 20_001, u32::MAX] {
            assert!(Generator::new(waveform(hz)).is_none());
        }
        for hz in [20, 20_000] {
            assert!(Generator::new(waveform(hz)).is_some());
        }
    }
}

#[test]
fn blocks_preserve_every_sample_and_end_in_silence() {
    for signal in SIGNALS {
        let total = signal.frames() as usize;
        let mut direct = vec![[i16::MAX; 2]; total + 31];
        Generator::new(signal).unwrap().render(&mut direct);

        let mut blocked = vec![[i16::MIN; 2]; direct.len()];
        let mut generator = Generator::new(signal).unwrap();
        generator.render(&mut []);
        for block in blocked.chunks_mut(113) {
            generator.render(block);
        }
        assert_eq!(blocked, direct, "{signal:?}");
        assert!(blocked[total..].iter().all(|&frame| frame == [0; 2]));
        let mut after_end = [[123; 2]; 16];
        generator.render(&mut after_end);
        assert_eq!(after_end, [[0; 2]; 16]);
    }
}

#[test]
fn fades_levels_and_channel_routing() {
    for signal in SIGNALS {
        let frames = render(signal);
        let muted_left = signal == Signal::Right;
        let muted_right = signal == Signal::Left;
        assert_eq!(frames[0], [0; 2]);
        assert_eq!(frames[frames.len() - 1], [0; 2]);
        let mut peak = 0;
        let mut energy = 0.0;
        for (index, &[left, right]) in frames.iter().enumerate() {
            let left = i32::from(left);
            let right = i32::from(right);
            match signal {
                Signal::Left => assert_eq!(right, 0),
                Signal::Right => assert_eq!(left, 0),
                Signal::AntiPhase => assert_eq!(left, -right),
                _ => assert_eq!(left, right),
            }
            let sample = if muted_left { right } else { left };
            let gain = index.min(frames.len() - 1 - index).min(480) as i32;
            assert!(left.abs() <= 3277 * gain / 480);
            assert!(right.abs() <= 3277 * gain / 480);
            peak = peak.max(sample.abs());
            energy += f64::from(sample).powi(2);
        }
        let rms = (energy / frames.len() as f64).sqrt();
        let dbfs = |amplitude: f64| 20.0 * (amplitude / 32768.0).log10();
        println!(
            "{signal:?}: peak {peak} ({:.2} dBFS), RMS {rms:.1} ({:.2} dBFS){}",
            dbfs(f64::from(peak)),
            dbfs(rms),
            if muted_left || muted_right {
                " on active channel"
            } else {
                ""
            },
        );
        let expected_db = match signal {
            Signal::Square(_) => -20.21,
            Signal::Triangle(_) | Signal::White => -24.79,
            Signal::Saw(_) => -25.08,
            Signal::Pink => -36.13,
            Signal::Brown => -32.75,
            _ => -23.03,
        };
        assert!((dbfs(rms) - expected_db).abs() < 0.1, "{signal:?}: {rms}");

        // A known 1 kHz signal also checks that the fade rises and falls
        // linearly, rather than merely remaining under the peak envelope.
        if signal == Signal::Sine(1000) {
            for base in [0, frames.len() - 480] {
                for index in base..base + 480 {
                    let reference = i32::from(frames[480 + index % 48][0]);
                    let gain = index.min(frames.len() - 1 - index);
                    let expected = reference * gain as i32 / 480;
                    assert!((i32::from(frames[index][0]) - expected).abs() <= 2);
                }
            }
        }
    }
}

fn frequency(frames: &[[i16; 2]], channel: usize) -> f64 {
    let rises = frames
        .windows(2)
        .filter(|pair| pair[0][channel] <= 0 && pair[1][channel] > 0)
        .count();
    rises as f64 * f64::from(SAMPLE_RATE) / (frames.len() - 1) as f64
}

#[test]
fn oscillator_frequencies_and_shapes() {
    for waveform in [Signal::Sine, Signal::Square, Signal::Triangle, Signal::Saw] {
        for hz in [20, 997, 20_000] {
            let frames = render(waveform(hz));
            let actual = frequency(&frames[480..48_481], 0);
            assert!((actual - f64::from(hz)).abs() <= 1.0, "{actual} vs {hz}");
        }
    }

    for (signal, expected) in [
        (Signal::Sine(1000), [2317, 2317, -2317, -2317]),
        (Signal::Square(1000), [3277, 3277, -3277, -3277]),
        (Signal::Triangle(1000), [1638, 1638, -1638, -1638]),
        (Signal::Saw(1000), [-2458, -819, 819, 2458]),
    ] {
        let frames = render(signal);
        for (offset, value) in [6, 18, 30, 42].into_iter().zip(expected) {
            assert!(
                (i32::from(frames[480 + offset][0]) - value).abs() <= 2,
                "{signal:?} at {offset}"
            );
        }
    }

    for signal in [
        Signal::Left,
        Signal::Right,
        Signal::InPhase,
        Signal::AntiPhase,
    ] {
        let frames = render(signal);
        for channel in 0..2 {
            let expected = match (signal, channel) {
                (Signal::Left, 1) | (Signal::Right, 0) => 0.0,
                _ => 1000.0,
            };
            assert_eq!(frequency(&frames[480..48_481], channel), expected);
        }
    }
}

#[test]
fn sweeps_follow_their_frequency_curves() {
    for signal in [Signal::Linear, Signal::Log] {
        let frames = render(signal);
        for fraction in [0.01, 0.10, 0.25, 0.50, 0.75, 0.90, 0.99] {
            let center = ((frames.len() - 1) as f64 * fraction).round() as usize;
            let actual = frequency(&frames[center - 2400..=center + 2400], 0);
            let expected = match signal {
                Signal::Linear => 20.0 + 19_980.0 * fraction,
                Signal::Log => 20.0 * 1000.0_f64.powf(fraction),
                _ => unreachable!(),
            };
            assert!(
                (actual - expected).abs() <= 10.0 + expected * 0.001,
                "{signal:?} at {fraction}: {actual} Hz vs {expected} Hz"
            );
        }
    }
}

// Average Hann-windowed Goertzel power at 16 equally spaced bins in each band.
fn band_power(frames: &[[i16; 2]], first_bin: usize) -> f64 {
    const SIZE: usize = 4096;
    let window: Vec<_> = (0..SIZE)
        .map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / SIZE as f64).cos())
        .collect();
    let mut power = 0.0;
    for block in frames.chunks_exact(SIZE) {
        for bin in (first_bin..first_bin * 2).step_by(first_bin / 16) {
            let coefficient = 2.0 * (std::f64::consts::TAU * bin as f64 / SIZE as f64).cos();
            let (mut previous, mut before_previous) = (0.0, 0.0);
            for (&[sample, _], weight) in block.iter().zip(&window) {
                let current = f64::from(sample) * weight + coefficient * previous - before_previous;
                (previous, before_previous) = (current, previous);
            }
            power += previous * previous + before_previous * before_previous
                - coefficient * previous * before_previous;
        }
    }
    power
}

#[test]
fn noise_has_the_expected_spectral_slopes() {
    for (signal, expected) in [
        (Signal::White, 0.0),
        (Signal::Pink, -3.0),
        (Signal::Brown, -6.0),
    ] {
        let frames = render(signal);
        let bands = [16, 64, 256].map(|bin| band_power(&frames[480..frames.len() - 480], bin));
        for pair in bands.windows(2) {
            let db_per_octave = 5.0 * (pair[1] / pair[0]).log10();
            println!("{signal:?}: {db_per_octave:.2} dB/octave");
            assert!(
                (db_per_octave - expected).abs() < 1.5,
                "{signal:?}: {db_per_octave}"
            );
        }
    }
}

#[test]
fn integer_hz_oscillators_repeat_at_the_live_playback_splice() {
    let second = SAMPLE_RATE as usize;
    // Compare only full-gain regions so the take's fades do not affect phase.
    let steady = 480..second - 480;
    for shape in [Signal::Sine, Signal::Square, Signal::Triangle, Signal::Saw] {
        for hz in [20, 997, 19_999, 20_000] {
            let signal = shape(hz);
            let frames = render(signal);
            let first = &frames[steady.clone()];
            let next = &frames[second + steady.start..second + steady.end];
            assert!(first == next, "{signal:?} changed across the splice");
            assert!(
                first
                    .iter()
                    .flatten()
                    .all(|sample| sample.unsigned_abs() <= 3277),
                "{signal:?} exceeded the output peak"
            );
        }
    }
}

#[test]
fn sampled_waves_stay_centered_even_at_three_samples_per_cycle() {
    for shape in [Signal::Saw, Signal::Square, Signal::Triangle] {
        for hz in [997, 1000, 16000, 20000] {
            let frames = render(shape(hz));
            let cycle_sum: i32 = frames[480..48_480]
                .iter()
                .map(|frame| i32::from(frame[0]))
                .sum();
            assert_eq!(cycle_sum, 0, "{hz} Hz");
        }
    }
}
