extern crate std;

use super::*;
use crate::peq::{Band, Kind, Profile};
use core::f64::consts::{PI, TAU};

const RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
const PCM_SCALE: f64 = 2_147_483_648.0;

fn band(kind: Kind, hz: u16, gain: i16, q: u16) -> Band {
    Band {
        enabled: true,
        kind,
        hz,
        gain,
        q,
    }
}

fn studio() -> Profile {
    let mut profile = Profile {
        preamp: -30,
        ..Profile::FLAT
    };
    for (slot, (hz, gain, q)) in [
        (65, 50, 77),
        (330, -40, 110),
        (1250, 35, 140),
        (3200, -50, 200),
        (6500, 40, 200),
        (11000, -30, 200),
    ]
    .into_iter()
    .enumerate()
    {
        profile.bands[slot] = band(Kind::Peak, hz, gain, q);
    }
    profile
}

// Analog numerator and denominator in descending powers of the prewarped s.
// Both oracles are independent of the firmware's digital coefficient formulas.
fn analog(band: Band) -> ([f64; 3], [f64; 3]) {
    let a = 10_f64.powf(f64::from(band.gain) / 400.0);
    let inv_q = 100.0 / f64::from(band.q);
    let damping = a.sqrt() * inv_q;
    match band.kind {
        Kind::Peak => ([1.0, a * inv_q, 1.0], [1.0, inv_q / a, 1.0]),
        Kind::LowShelf => ([a, a * damping, a * a], [a, damping, 1.0]),
        Kind::HighShelf => ([a * a, a * damping, a], [1.0, damping, a]),
    }
}

fn reference_db(profile: &Profile, rate: u32, hz: f64) -> f64 {
    profile
        .bands
        .iter()
        .filter(|band| band.enabled)
        .map(|&band| {
            let (b, a) = analog(band);
            let warped = (PI * hz / f64::from(rate)).tan()
                / (PI * f64::from(band.hz) / f64::from(rate)).tan();
            let power = |[quadratic, linear, constant]: [f64; 3]| {
                (constant - quadratic * warped * warped).powi(2) + (linear * warped).powi(2)
            };
            10.0 * (power(b) / power(a)).log10()
        })
        .sum()
}

fn edge_profile() -> Profile {
    let mut profile = Profile {
        preamp: -60,
        ..studio()
    };
    profile.bands[6] = band(Kind::Peak, 20, 120, 1000);
    profile.bands[7] = band(Kind::HighShelf, 20_000, 100, 1000);
    profile.bands[8] = band(Kind::LowShelf, 27, -43, 220);
    profile.bands[9] = band(Kind::Peak, 20_000, -85, 1000);
    profile
}

#[test]
fn studio_import_matches_reference_with_auto_trim() {
    use crate::peq::import::{Import, parse};
    let file = include_bytes!("../../../docs/development/STUDIO01.txt");
    let expected = Profile {
        preamp: -59,
        ..studio()
    };
    assert_eq!(
        parse("STUDIO01.txt", file, 48_000),
        Ok(Import::Ready(expected))
    );
}

#[test]
fn studio_response_headroom_and_trim() {
    let profile = studio();
    let prepared = Prepared::new(&profile, 48_000).unwrap();
    let headroom = prepared.headroom();
    assert!((headroom.peak_db - 4.868).abs() < 0.002, "{headroom:?}");
    assert_eq!(headroom.required_tenths, 59);
    assert!((headroom.net_db(profile.preamp) - 1.868).abs() < 0.002);
    let retrimmed = prepared.with_preamp(-59).unwrap();
    assert_eq!(prepared.response_db(65.0), retrimmed.response_db(65.0));
    assert!(!headroom.limited());
    assert!(prepared.response_db(24_001.0).is_none());
    assert!(prepared.response_db(f64::NAN).is_none());
}

#[test]
fn fixed_response_and_peak_match_independent_analog_sweep() {
    for rate in RATES {
        let mut overlapping = Profile::FLAT;
        overlapping.bands.fill(band(Kind::Peak, 20, 120, 1000));
        let mut max_response_error: f64 = 0.0;
        let mut max_peak_error: f64 = 0.0;
        for profile in [studio(), edge_profile(), overlapping] {
            let prepared = Prepared::new(&profile, rate).unwrap();
            let nyquist = f64::from(rate) / 2.0;
            let mut reference_peak: f64 = f64::NEG_INFINITY;
            for i in 0..=20_000 {
                let t = f64::from(i) / 20_000.0;
                let edge = 5.0 * (nyquist / 5.0).powf(t);
                for hz in [nyquist * t, edge, nyquist - edge] {
                    let hz = hz.clamp(0.0, nyquist);
                    let reference = reference_db(&profile, rate, hz);
                    let actual = prepared.response_db(hz).unwrap();
                    max_response_error = max_response_error.max((actual - reference).abs());
                    reference_peak = reference_peak.max(reference);
                }
            }
            let peak = prepared.headroom().peak_db;
            max_peak_error = max_peak_error.max((peak - reference_peak).abs());
            assert!(prepared.headroom().limited() || profile != overlapping);
        }
        std::eprintln!(
            "{rate} Hz: response error {max_response_error:.6} dB, peak error {max_peak_error:.6} dB"
        );
        assert!(max_response_error < 0.32);
        assert!(max_peak_error < 0.015);
    }
}

struct Reference {
    coeff: [([f64; 3], [f64; 3]); 10],
    delay: [[f64; 2]; 10],
    trim: f64,
}

impl Reference {
    fn new(profile: &Profile, rate: u32) -> Self {
        let mut coeff = [([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]); 10];
        for (&band, slot) in profile.bands.iter().zip(&mut coeff) {
            if !band.enabled {
                continue;
            }
            let (b, a) = analog(band);
            let k = (PI * f64::from(band.hz) / f64::from(rate)).tan();
            let bilinear = |[c2, c1, c0]: [f64; 3]| {
                [
                    c2 + c1 * k + c0 * k * k,
                    2.0 * (c0 * k * k - c2),
                    c2 - c1 * k + c0 * k * k,
                ]
            };
            let a = bilinear(a);
            *slot = (bilinear(b).map(|x| x / a[0]), a.map(|x| x / a[0]));
        }
        Self {
            coeff,
            delay: [[0.0; 2]; 10],
            trim: 10_f64.powf(f64::from(profile.preamp) / 200.0),
        }
    }

    fn process(&mut self, mut sample: f64) -> f64 {
        for ((b, a), state) in self.coeff.iter().zip(&mut self.delay) {
            let y = b[0] * sample + state[0];
            state[0] = b[1] * sample - a[1] * y + state[1];
            state[1] = b[2] * sample - a[2] * y;
            sample = y;
        }
        sample * self.trim
    }
}

#[test]
fn stereo_impulse_and_pcm_match_independent_double_precision() {
    for rate in RATES {
        let mut max_error: f64 = 0.0;
        for profile in [studio(), edge_profile()] {
            let mut engine = Engine::new();
            engine.reset(&Prepared::new(&profile, rate).unwrap());
            engine.process(&mut [[0, 0]; 256]);
            let mut reference = Reference::new(&profile, rate);
            let mut random = 1u32;
            for i in 0..40_000 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let input = if i == 0 {
                    1 << 24
                } else if i < 4096 {
                    0
                } else {
                    let phase = TAU * f64::from(i) / f64::from(rate);
                    (phase.mul_add(20.0, 0.0).sin() * 4_000_000.0
                        + (phase * 19_997.0).sin() * 400_000.0) as i32
                        + ((random as i32) >> 10)
                };
                let mut frame = [[input, 0]];
                engine.process(&mut frame);
                let expected = reference.process(f64::from(input));
                max_error = max_error.max((f64::from(frame[0][0]) - expected).abs());
                assert_eq!(frame[0][1], 0);
            }
            assert_eq!(engine.take_clips(), Clips::default());
        }
        std::eprintln!(
            "{rate} Hz: PCM error {max_error:.1} LSBs ({:.8} FS)",
            max_error / PCM_SCALE
        );
        assert!(max_error / PCM_SCALE < 1e-4);
    }
}

#[test]
fn bass_reduction_full_scale_reversal_clip_telemetry() {
    const RATE: u32 = 44_100;
    const INITIAL: [i32; 2] = [i32::MAX, i32::MIN];
    const REVERSED: [i32; 2] = [i32::MIN, i32::MAX];
    let mut profile = crate::peq::builtin(2); // Bass Reduction
    profile.bands[1] = Band {
        enabled: true,
        gain: -5,
        ..Band::NEUTRAL
    };
    let prepared = Prepared::new(&profile, RATE).unwrap();
    let auto = -(prepared.headroom().required_tenths as i16);
    let min = f64::from(i32::MIN);
    let max = f64::from(i32::MAX);

    for (label, preamp, should_clip) in [
        ("Unity", 0, true),
        ("Auto", auto, true),
        ("Manual", -32, false),
    ] {
        let mut engine = Engine::new();
        engine.reset(&prepared.with_preamp(preamp).unwrap());
        let mut references = INITIAL.map(|_| Reference::new(&Profile { preamp, ..profile }, RATE));

        // Hold both polarities long enough for the fade and filter histories to settle.
        let mut pcm = [INITIAL; 4096];
        engine.process(&mut pcm);
        assert!(engine.settled());
        assert_eq!(engine.take_clips(), Clips::default(), "{label} warmup");
        for _ in &pcm {
            for (reference, input) in references.iter_mut().zip(INITIAL) {
                reference.process(f64::from(input));
            }
        }

        pcm.fill(REVERSED);
        engine.process(&mut pcm);
        let clips = engine.take_clips();

        let mut reference_clips = 0;
        let mut reference_peak: f64 = 0.0;
        let mut output_peak: f64 = 0.0;
        let mut max_error: f64 = 0.0;
        for frame in pcm {
            for ((reference, input), output) in references.iter_mut().zip(REVERSED).zip(frame) {
                let expected = reference.process(f64::from(input));
                reference_clips += u32::from(expected < min || expected > max);
                reference_peak = reference_peak.max(expected.abs());
                output_peak = output_peak.max(f64::from(output).abs());
                max_error = max_error.max((f64::from(output) - expected.clamp(min, max)).abs());
            }
        }
        std::eprintln!(
            "{label} ({:.1} dB): {clips:?}, output peak {:.9} FS, unclipped reference peak {:.9} FS, max error {max_error:.1} LSBs",
            f64::from(preamp) / 10.0,
            output_peak / PCM_SCALE,
            reference_peak / PCM_SCALE
        );
        assert_eq!(clips.internal, 0, "{label}");
        assert_eq!(clips.output > 0, should_clip, "{label}");
        assert_eq!(clips.output, reference_clips, "{label}");
        assert!(max_error / PCM_SCALE < 1e-4, "{label}: {max_error} LSBs");
    }
}

#[test]
fn bypass_ramps_latest_revision_and_clip_telemetry() {
    let mut engine = Engine::new();
    let pcm = [[i32::MAX, i32::MIN], [1, -1], [0, 0]];
    let mut block = pcm;
    engine.process(&mut block);
    assert_eq!(block, pcm);

    let loud = Prepared::BYPASS.with_preamp(120).unwrap();
    engine.configure(&loud);
    assert!(!engine.settled());
    engine.process(&mut [[0, 0]; 256]);
    assert!(engine.settled());
    let mut block = pcm;
    engine.process(&mut block);
    assert_eq!(block, [[i32::MAX, i32::MIN], [4, -4], [0, 0]]);
    assert_eq!(
        engine.take_clips(),
        Clips {
            output: 2,
            internal: 0
        }
    );
    assert_eq!(engine.take_clips(), Clips::default());

    let first = Prepared::new(&studio(), 48_000).unwrap();
    let latest = Prepared::new(&edge_profile(), 48_000).unwrap();
    engine.configure(&first);
    let mut fade_out = [[1 << 20, 0]; 128];
    engine.process(&mut fade_out);
    assert!(fade_out.windows(2).all(|pair| pair[0][0] >= pair[1][0]));
    engine.configure(&latest);
    engine.process(&mut [[0; 2]; 384]);
    assert!(engine.settled());
    assert_eq!(engine.active, latest);

    engine.reset(&first);
    engine.configure(&latest);
    let mut first_frame = [[1 << 20, 0]];
    engine.process(&mut first_frame);
    assert_eq!(first_frame, [[0, 0]]);
    assert_eq!(engine.active, latest);
}

#[test]
fn shelf_endpoints_and_edge_designs() {
    for rate in RATES {
        let nyquist = f64::from(rate) / 2.0;
        for kind in [Kind::Peak, Kind::LowShelf, Kind::HighShelf] {
            for hz in [20, 100, 2500, 18_000, 20_000] {
                for q in [10, 71, 1000] {
                    for gain in [-120, -1, 1, 120] {
                        let mut band = band(kind, hz, gain, q);
                        band.enabled = false;
                        for frequency in [0.0, nyquist] {
                            let actual = band_response_db(&band, rate, frequency).unwrap();
                            let boosted_end = (kind == Kind::LowShelf && frequency == 0.0)
                                || (kind == Kind::HighShelf && frequency == nyquist);
                            let expected = if boosted_end {
                                f64::from(gain) / 10.0
                            } else {
                                0.0
                            };
                            assert!(
                                (actual - expected).abs() < 0.02,
                                "{actual} {expected} {band:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn incremental_preparation_is_bounded_and_cancellable() {
    let profile = edge_profile();
    let mut prep = Preparation::new(&profile, 96_000).unwrap();
    assert!(prep.poll().unwrap().is_none());
    prep = Preparation::new(&studio(), 48_000).unwrap();
    let (steps, prepared) = (0..4096)
        .find_map(|step| prep.poll().unwrap().map(|prepared| (step, prepared)))
        .unwrap();
    assert!(
        (10..=200).contains(&steps),
        "{steps} polls before completion"
    );
    assert_eq!(Prepared::new(&studio(), 48_000), Some(prepared));
    assert!(matches!(
        Preparation::new(&profile, 40_000),
        Err(PrepareError::InvalidProfile)
    ));
}

fn prepare_counted(profile: &Profile, rate: u32) -> (Prepared, usize) {
    let mut job = Preparation::new(profile, rate).unwrap();
    for polls in 1..=2500 {
        if let Some(prepared) = job.poll().unwrap() {
            return (prepared, polls);
        }
    }
    panic!("preparation did not finish within its poll bound")
}

#[test]
fn isolated_cuts_use_the_quantized_section_extrema() {
    let mut resonant = Profile::FLAT;
    resonant.bands[9] = band(Kind::LowShelf, 20, -120, 1000);
    for rate in RATES {
        for profile in [crate::peq::builtin(2), crate::peq::builtin(4), resonant] {
            let (prepared, polls) = prepare_counted(&profile, rate);
            assert_eq!(polls, 2);
            if profile == resonant {
                assert!(prepared.headroom().peak_db > 0.5);
            } else {
                assert_eq!(prepared.headroom().required_tenths, 10);
                assert_eq!(prepared.shift, 3);
            }
            check_dense_quantized_peak(&profile, rate, &prepared);
        }
    }
}

// Evaluate the quantized transfer function as an explicit complex dot
// product in f64, independently of the sweep's half-spectrum coordinates.
fn check_dense_quantized_peak(profile: &Profile, rate: u32, prepared: &Prepared) {
    let mut peak: f64 = 0.0;
    let mut prefix: f64 = 1.0;
    let nyquist = f64::from(rate) * 0.5;
    let mut sample = |hz: f64| {
        let (sin, cos) = (PI * hz / nyquist).sin_cos();
        let mut power = 1.0;
        for section in &prepared.coeff[..usize::from(prepared.count)] {
            let [b0, b1, b2] = section.b.map(f64::from);
            let [a1, a2] = section.feedback.map(|a| -f64::from(a));
            let a0 = f64::from(1 << section.bits);
            let squared = |c0: f64, c1: f64, c2: f64| {
                let real = (c0 + c2) * cos + c1;
                let imag = (c0 - c2) * sin;
                real * real + imag * imag
            };
            power *= squared(b0, b1, b2) / squared(a0, a1, a2);
            prefix = prefix.max(power);
        }
        peak = peak.max(power);
    };
    for i in 0..=40_000 {
        let t = f64::from(i) / 40_000.0;
        let edge = (nyquist + 1.0).powf(t) - 1.0;
        for hz in [nyquist * t, edge, nyquist - edge] {
            sample(hz.clamp(0.0, nyquist));
        }
    }
    // Densely sample the neighborhoods of individual sections as well.
    for band in profile.bands.iter().filter(|band| band.enabled) {
        let center = f64::from(band.hz);
        for i in -2000..=2000 {
            sample(center * (f64::from(i) / 2000.0).exp());
        }
    }
    let dense_db = 10.0 * peak.log10();
    let measured = prepared.headroom();
    assert!(
        (measured.peak_db - dense_db).abs() < 0.003,
        "{rate} Hz {profile:?}: {measured:?} vs {dense_db:.6} dB"
    );
    assert!(f64::from(measured.required_tenths) / 10.0 >= dense_db + 1.0 - 0.000_01);
    assert!(prefix <= 4_f64.powi(i32::from(prepared.shift) - 3) * 1.000_001);
}

#[test]
fn preparation_sweep_resolves_near_dc_and_close_peaks() {
    let mut close = Profile::FLAT;
    for (index, (hz, gain, q)) in [
        (20, 110, 1000),
        (21, -90, 980),
        (22, 105, 1000),
        (23, -91, 1000),
        (29, 70, 880),
        (8600, -120, 1000),
        (9000, 120, 1000),
        (9530, 106, 990),
        (9690, -120, 1000),
        (10_103, 90, 700),
    ]
    .into_iter()
    .enumerate()
    {
        close.bands[index] = band(Kind::Peak, hz, gain, q);
    }
    let mut treble = Profile::FLAT;
    for (slot, (kind, hz, gain, q)) in treble.bands.iter_mut().zip([
        (Kind::LowShelf, 9343, 18, 808),
        (Kind::LowShelf, 20_000, 75, 934),
        (Kind::LowShelf, 18_103, -69, 706),
        (Kind::HighShelf, 19_594, 75, 983),
        (Kind::HighShelf, 20_000, 106, 765),
        (Kind::LowShelf, 9251, -84, 753),
        (Kind::HighShelf, 15_859, 22, 768),
        (Kind::LowShelf, 19_148, 19, 911),
        (Kind::HighShelf, 20_000, 54, 798),
        (Kind::Peak, 16_489, 107, 714),
    ]) {
        *slot = band(kind, hz, gain, q);
    }
    let (prepared, _) = prepare_counted(&treble, 44_100);
    check_dense_quantized_peak(&treble, 44_100, &prepared);
    let mut octaves = Profile::FLAT;
    for (index, slot) in octaves.bands.iter_mut().enumerate() {
        *slot = band(Kind::Peak, 20 << index, 35, 1000);
    }
    for rate in RATES {
        for profile in [studio(), edge_profile(), close, octaves] {
            let (prepared, polls) = prepare_counted(&profile, rate);
            std::eprintln!(
                "{rate} Hz: {polls} polls, {:.6} dB peak",
                prepared.headroom().peak_db
            );
            // Three polls per active section, one edge transition and one
            // completion are outside the frequency sample count.
            assert!(polls - (3 * usize::from(prepared.count) + 2) <= 200);
            check_dense_quantized_peak(&profile, rate, &prepared);
        }
    }
}

#[test]
fn filter_switch_and_trim_are_independent_of_block_partition() {
    let first = Prepared::new(&studio(), 48_000).unwrap();
    let latest = Prepared::new(&edge_profile(), 48_000).unwrap();
    let mut whole = Engine::new();
    let mut split = Engine::new();
    whole.reset(&first);
    split.reset(&first);
    let mut signal = [[0; 2]; 769];
    for (i, frame) in signal.iter_mut().enumerate() {
        let n = i as i32;
        *frame = [(-n * 67_211) % 1_048_576, (n * 81_221) % 1_048_576];
    }
    for engine in [&mut whole, &mut split] {
        engine.process(&mut [[-812_000, 432_000]; 320]);
        engine.configure(&latest);
    }
    let mut expected = signal;
    whole.process(&mut expected);
    for block in signal.chunks_mut(31) {
        split.process(block);
    }
    assert_eq!(signal, expected);
    assert!(whole.settled() && split.settled());
    assert_eq!(whole.take_clips(), split.take_clips());
}
