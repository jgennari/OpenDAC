//! Offline regression for the desktop spec → bench report → stereo PCM path.

use echolab::bench::{Plan, render::Renderer, wire};
use echolab_sim::bench::parse;
use std::f64::consts::TAU;

type Frame = [i32; 2];

const RATE: usize = 48_000;
const PEAK: f64 = (1 << 29) as f64;
const RAMP: usize = 512;

fn render_cases(plan: Plan, case_ms: &[usize], gap_ms: usize) -> Vec<Vec<Frame>> {
    let sequence = 0xa3e7;
    let report = wire::encode(sequence, wire::Request::Run(plan));
    let Some((received, wire::Request::Run(decoded))) = wire::decode(&report) else {
        panic!("bench report did not decode as a run");
    };
    assert_eq!(received, sequence);
    let mut renderer = Renderer::new(decoded);
    let mut cases = Vec::new();
    for (index, &ms) in case_ms.iter().enumerate() {
        if index != 0 {
            for frame in 0..gap_ms * (RATE / 1000) {
                assert_eq!(
                    renderer.next_frame(),
                    Some([0; 2]),
                    "gap before case {index}, frame {frame}"
                );
            }
        }
        cases.push(
            (0..ms * (RATE / 1000))
                .map(|frame| {
                    renderer
                        .next_frame()
                        .unwrap_or_else(|| panic!("run ended early at case {index}, frame {frame}"))
                })
                .collect(),
        );
    }
    assert_eq!(
        renderer.next_frame(),
        None,
        "run exceeded expected duration"
    );
    let elapsed_ms = case_ms.iter().sum::<usize>() + (case_ms.len() - 1) * gap_ms;
    assert!(elapsed_ms <= 2000);
    assert_eq!(renderer.frames_sent() as usize, elapsed_ms * (RATE / 1000));
    cases
}

fn preset(name: &str, case_ms: &[usize], gap_ms: usize) -> Vec<Vec<Frame>> {
    let plans = parse(name).unwrap();
    assert_eq!(plans.len(), 1, "{name}");
    render_cases(plans[0], case_ms, gap_ms)
}

fn plateau(samples: &[Frame]) -> &[Frame] {
    &samples[RAMP..samples.len() - RAMP]
}

fn peak(samples: &[Frame], channel: usize) -> f64 {
    samples
        .iter()
        .map(|pair| f64::from(pair[channel]).abs())
        .fold(0.0, f64::max)
}

fn expected_peak(attenuation: i32) -> f64 {
    PEAK * 10.0_f64.powf(f64::from(18 - attenuation) / 20.0)
}

fn assert_near(actual: f64, expected: f64, tolerance: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{context}: measured {actual}, expected {expected} within {tolerance}"
    );
}

fn assert_peak(samples: &[Frame], channel: usize, attenuation: i32) {
    let expected = expected_peak(attenuation);
    assert_near(
        peak(plateau(samples), channel),
        expected,
        expected * 0.003,
        "PCM peak",
    );
}

fn measured_hz(samples: &[Frame], channel: usize) -> f64 {
    // Interpolate rising zero crossings, then average periods between them.
    let mut crossings = samples.windows(2).enumerate().filter_map(|(index, pair)| {
        let a = f64::from(pair[0][channel]);
        let b = f64::from(pair[1][channel]);
        (a <= 0.0 && b > 0.0).then(|| index as f64 - a / (b - a))
    });
    let first = crossings.next().expect("missing rising zero crossing");
    let (cycles, last) = crossings
        .enumerate()
        .last()
        .expect("frequency window must span at least one full cycle");
    (cycles + 1) as f64 * RATE as f64 / (last - first)
}

#[test]
fn reference_preset_matches_scope_burst_exactly() {
    let cases = preset("reference", &[2000], 0);
    let samples = &cases[0];
    // Reconstruct the legacy 1 kHz scope_burst cycle at 48 kHz from the
    // rounded sine, independent of the benchmark renderer's lookup table.
    let cycle: [i32; 48] = std::array::from_fn(|phase| {
        ((1 << 20) as f64 * (TAU * phase as f64 / 48.0).sin()).round() as i32
    });
    for (index, &pair) in samples.iter().enumerate() {
        let gain = index.min(96_000 - index).min(512) as i32;
        assert_eq!(pair, [cycle[index % 48] * gain; 2], "frame {index}");
    }
}

#[test]
fn routed_presets_produce_the_requested_tones() {
    let channels = preset("channels", &[375; 4], 100);
    let reference = &channels[0];
    assert_peak(reference, 0, 18);
    for (index, &[tone, _]) in reference.iter().enumerate() {
        assert_eq!(channels[0][index], [tone, tone]);
        assert_eq!(channels[1][index], [tone, 0]);
        assert_eq!(channels[2][index], [0, tone]);
        assert_eq!(channels[3][index], [tone, -tone]);
    }

    let levels = preset("levels", &[250; 6], 50);
    for (samples, attenuation) in levels.iter().zip([18, 24, 30, 36, 48, 60]) {
        assert_peak(samples, 0, attenuation);
    }

    let tones = preset("frequencies", &[250; 6], 50);
    for (samples, hz) in tones
        .iter()
        .zip([20.0, 100.0, 1000.0, 5000.0, 10_000.0, 20_000.0])
    {
        assert_near(
            measured_hz(plateau(samples), 0),
            hz,
            hz * 0.005,
            "fixed tone",
        );
    }
}

#[test]
fn waveform_and_silence_presets_produce_distinct_shapes() {
    let waves = preset("waves", &[375; 4], 100);
    // Two samples on the first full-gain cycle distinguish all four
    // waveforms while staying clear of the square and saw discontinuities.
    for (samples, (eighth, quarter)) in waves.iter().zip([
        (std::f64::consts::FRAC_1_SQRT_2, 1.0),
        (1.0, 1.0),
        (0.5, 1.0),
        (-0.75, -0.5),
    ]) {
        assert_near(
            f64::from(samples[534][0]) / PEAK,
            eighth,
            0.003,
            "eighth cycle",
        );
        assert_near(
            f64::from(samples[540][0]) / PEAK,
            quarter,
            0.003,
            "quarter cycle",
        );
    }

    let silence = preset("silence", &[2000], 0);
    assert!(silence[0].iter().all(|&pair| pair == [0; 2]));
}

#[test]
fn sweep_presets_follow_distinct_frequency_curves() {
    let sweeps = preset("sweeps", &[900; 2], 100);
    for (samples, logarithmic) in sweeps.iter().zip([false, true]) {
        for percent in [10, 25, 50, 75, 97] {
            let middle = samples.len() * percent / 100;
            let half_window = samples.len() / 50;
            let fraction = middle as f64 / (samples.len() - 1) as f64;
            let expected = if logarithmic {
                20.0 * 1000.0_f64.powf(fraction)
            } else {
                20.0 + 19_980.0 * fraction
            };
            let actual = measured_hz(&samples[middle - half_window..middle + half_window], 0);
            let context = format!("sweep at {percent}% (logarithmic={logarithmic})");
            assert_near(actual, expected, expected * 0.07, &context);
        }
    }
}

#[test]
fn noise_presets_have_nonzero_power_and_distinct_coloring() {
    let noises = preset("noise", &[500; 3], 100);
    for (samples, (name, lag_one_range)) in noises.iter().zip([
        ("white", -0.06..0.06),
        ("pink", 0.35..0.9),
        ("brown", 0.96..1.0),
    ]) {
        let signal: Vec<_> = plateau(samples)
            .iter()
            .map(|&[left, right]| {
                assert_eq!(left, right, "{name}");
                f64::from(left) / PEAK
            })
            .collect();
        let count = signal.len() as f64;
        let mean = signal.iter().sum::<f64>() / count;
        let power = signal.iter().map(|&x| (x - mean).powi(2)).sum::<f64>();
        let deviation = (power / count).sqrt();
        assert!(
            (0.07..0.65).contains(&deviation),
            "{name}: deviation {deviation}"
        );
        assert!(mean.abs() < 0.15, "{name}: mean {mean}");
        let lag_one = signal
            .windows(2)
            .map(|x| (x[0] - mean) * (x[1] - mean))
            .sum::<f64>()
            / power;
        assert!(
            lag_one_range.contains(&lag_one),
            "{name}: lag-one correlation {lag_one}"
        );
    }
}

#[test]
fn custom_matrix_preserves_signal_and_timing_through_the_report() {
    let spec = "gap=500: route=left,anti hz=750,1500 attenuation=24,36 ms=25,250 \
                + wave=triangle route=right hz=1000 attenuation=30 ms=1250";
    let plans = parse(spec).unwrap();
    assert_eq!(plans.len(), 16);
    let mut plans = plans.into_iter();
    for anti in [false, true] {
        for hz in [750.0, 1500.0] {
            for attenuation in [24, 36] {
                for ms in [25, 250] {
                    let cases = render_cases(plans.next().unwrap(), &[ms, 1250], 500);
                    let first = &cases[0];
                    let second = &cases[1];

                    for &[left, right] in first {
                        assert_eq!(right, if anti { -left } else { 0 });
                    }
                    assert!(second.iter().all(|pair| pair[0] == 0));
                    assert_peak(first, 0, attenuation);
                    assert_peak(second, 1, 30);
                    assert_near(measured_hz(plateau(first), 0), hz, 0.5, "custom first case");
                    assert_near(
                        measured_hz(plateau(second), 1),
                        1000.0,
                        0.5,
                        "custom second case",
                    );

                    // Both cases taper at each boundary, even after the silent gap.
                    for (samples, channel, db) in [(first, 0, attenuation), (second, 1, 30)] {
                        let full = expected_peak(db);
                        assert_eq!(samples[0], [0; 2]);
                        for edge in [&samples[..128], &samples[samples.len() - 128..]] {
                            let edge_peak = peak(edge, channel);
                            assert!(
                                (full * 0.10..full * 0.26).contains(&edge_peak),
                                "ramp peak {edge_peak}, full peak {full}"
                            );
                        }
                    }
                }
            }
        }
    }
}
