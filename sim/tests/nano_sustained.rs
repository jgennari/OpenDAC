//! Full-length, offline Virtual Nano playback. No USB or host audio device.
use opendac::ui::Event;
use opendac_sim::nano::Nano;
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Instant,
};

const FRAMES: usize = 11_149_440; // 232.28 s at 48 kHz, matching the physical track.
const INPUT: usize = FRAMES * 147 / 160; // Same duration at the 44.1 kHz source rate.
const OUTPUT_FRAMES: usize = INPUT; // Native-rate playback emits every source frame.
const STEP: u32 = 384_000; // 16 ms of guest CPU budget.
const SYSTEM_HZ: u64 = 48_000_000;

// A capture can start between serializer edges. Use the elapsed board
// cycles, which also include peripheral stalls outside the CPU budget.
fn cadence(cycles: u64, rate: u64) -> std::ops::RangeInclusive<u64> {
    let frames = cycles * rate;
    frames / SYSTEM_HZ..=frames.div_ceil(SYSTEM_HZ)
}

fn source() -> Vec<[i16; 2]> {
    let mut noise = 44100u32;
    (0..INPUT)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / 44100.;
            let mut texture = || {
                noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                let amplitude = 32 + 2 * 400usize.saturating_sub(i % 8192);
                ((noise >> 16) as f64 / 32768. - 1.) * amplitude as f64
            };
            let bass = 4800. * (110. * t + 1.2).sin() + 900. * (220. * t).sin();
            let chord = 3400. * (261.626 * t + 0.5).sin() + 1800. * (329.628 * t).sin();
            let lead = 2700. * (391.995 * t + 2.2).sin() + 800. * (783.99 * t).sin();
            let env = 0.78 + 0.18 * (2.4 * t + 0.7).sin();
            [
                (env * (bass + chord + lead / 3.) + texture()).round() as i16,
                (env * (bass + chord / 3. + lead) + texture()).round() as i16,
            ]
        })
        .collect()
}

fn encode(pcm: &[[i16; 2]]) -> Vec<u8> {
    let mut child = Command::new("flac")
        .args([
            "--silent",
            "--force-raw-format",
            "--endian=little",
            "--sign=signed",
            "--channels=2",
            "--bps=16",
            "--sample-rate=44100",
            "--blocksize=4096",
            "--no-padding",
            "--no-seektable",
            "--stdout",
        ])
        .arg(format!("--input-size={}", pcm.len() * 4))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("install flac");
    let mut input = child.stdin.take().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for chunk in pcm.chunks(8192) {
                let bytes: Vec<_> = chunk
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                input.write_all(&bytes).unwrap();
            }
        });
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        result.stdout
    })
}

#[test]
#[ignore = "requires flac, a linked player and a release build"]
fn sustained_flac() {
    let rx = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&rx).unwrap();
    let src = source();
    let file = encode(&src);
    eprintln!("{} bytes of FLAC, {} input frames", file.len(), src.len());
    nano.mount(vec![("SUSTAIN.flac".into(), file)]).unwrap();
    nano.run(16_000_000).unwrap();
    for _ in 0..2 {
        nano.input(Event::Select);
        nano.run(5_000_000).unwrap();
    }
    let browser = *nano.frame();
    nano.drain();
    nano.input(Event::Play);
    let start = Instant::now();
    let first = (0..OUTPUT_FRAMES).find(|&i| src[i] != [0, 0]).unwrap();
    let mut offset = None;
    let mut frames = 0;
    let mut count: usize = 0;
    let mut restored = 0;
    for tick in 0..(OUTPUT_FRAMES / 705 + 300) {
        let before = nano.cycles();
        nano.run(STEP).unwrap();
        let pcm = nano.drain();
        assert!(pcm.len().is_multiple_of(2));
        // Empty FIFO intervals produce no samples in the emulator. Verify
        // cadence separately so even a gap followed by correct PCM fails.
        let expected_frames = cadence(nano.cycles() - before, 44_100);
        if frames > 0 && frames + *expected_frames.end() as usize <= OUTPUT_FRAMES {
            let tick_frames = pcm.len() as u64 / 2;
            assert!(
                expected_frames.contains(&tick_frames),
                "I²S gap at tick {tick}: {tick_frames} frames"
            );
        }
        for pair in pcm.chunks_exact(2) {
            if offset.is_none() && pair != [0, 0] {
                offset = Some(
                    count
                        .checked_sub(first)
                        .expect("missing silent startup frames"),
                );
                frames = first;
            }
            if offset.is_some() && frames < OUTPUT_FRAMES {
                // The signed high half of each 32-bit slot is the original PCM16 sample.
                if pair != src[frames] {
                    eprintln!("probe {:?}", nano.playback_probe());
                    // Keep USB out of the measured path. On failure collect the
                    // guest fault and underrun counts before reporting the pair.
                    if nano.device_enumerate().is_ok() {
                        eprintln!("NTV1 {:?}", nano.device_ntv1(12));
                    }
                }
                assert_eq!(
                    pair, src[frames],
                    "mismatch at stereo frame {frames}, tick {tick}"
                );
                frames += 1;
                if frames.is_multiple_of(1_323_000) {
                    eprintln!("{}s exact, elapsed {:.2?}", frames / 44100, start.elapsed());
                }
            }
            count += 1;
        }
        if frames == OUTPUT_FRAMES && pcm.is_empty() && *nano.frame() == browser {
            restored += 1;
            if restored == 5 {
                break;
            }
        } else {
            restored = 0;
        }
        assert!(tick < 180 || offset.is_some(), "no signal");
    }
    assert_eq!(frames, OUTPUT_FRAMES);
    assert_eq!(restored, 5, "missing browser row after EOF");
    eprintln!(
        "{frames} exact frames, startup {offset:?}, total {count}, elapsed {:.2?}",
        start.elapsed()
    );
}

/// Use local recordings without committing audio. Check the linked firmware
/// from a cold boot for each rate, including the SD read and prefill path.
#[test]
#[ignore = "requires a linked player and 24-bit stereo 88200.flac and 96000.flac under NANO_HIRES"]
fn local_high_rate_playback() {
    check_local_flac("NANO_HIRES", false);
}

#[test]
#[ignore = "requires a linked player and copies made by `opendac-xtask prepare-nano-flac` in NANO_COPIES"]
fn local_prepared_playback() {
    check_local_flac("NANO_COPIES", true);
}

fn check_local_flac(folder: &str, prepared: bool) {
    let image = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let dir = std::path::PathBuf::from(std::env::var_os(folder).expect("set recording directory"));
    let mut failures = vec![];
    for rate in [88200, 96000] {
        let data = std::fs::read(dir.join(format!("{rate}.flac"))).unwrap();
        assert_eq!(&data[..4], b"fLaC");
        let info = u64::from_be_bytes(data[18..26].try_into().unwrap());
        assert_eq!(info >> 44, if prepared { 48000 } else { rate });
        assert_eq!((info >> 41) & 7, 1); // stereo
        assert_eq!(((info >> 36) & 31) + 1, if prepared { 16 } else { 24 });
        let mut nano = Nano::load(&image).unwrap();
        nano.mount(vec![("HIGH.flac".into(), data)]).unwrap();
        nano.run(16_000_000).unwrap();
        for _ in 0..2 {
            nano.input(Event::Select);
            nano.run(5_000_000).unwrap();
        }
        nano.drain();
        nano.input(Event::Play);
        let output_rate = if prepared { 48_000 } else { rate };
        let mut active_since = None;
        let mut elapsed = 0;
        let mut frames = 0;
        for _ in 0..1500 {
            let before = nano.cycles();
            nano.run(STEP).unwrap();
            let pcm = nano.drain();
            assert!(pcm.len().is_multiple_of(2));
            let Some(start) = active_since else {
                if pcm.iter().any(|s| s.unsigned_abs() > 1) {
                    active_since = Some(nano.cycles());
                }
                continue;
            };

            let captured = pcm.len() as u64 / 2;
            let next_elapsed = nano.cycles() - start;
            let next_frames = frames + captured;
            if !cadence(nano.cycles() - before, output_rate).contains(&captured)
                || !cadence(next_elapsed, output_rate).contains(&next_frames)
            {
                eprintln!("{rate} Hz: interrupted after {elapsed} cycles with {captured} frames");
                break;
            }
            frames = next_frames;
            elapsed = next_elapsed;
            if elapsed >= SYSTEM_HZ * 10 {
                break;
            }
        }
        eprintln!("{rate} Hz: {frames} output frames in {elapsed} cycles after first signal");
        if elapsed < SYSTEM_HZ * 10 {
            failures.push(rate);
        }
    }
    assert!(
        failures.is_empty(),
        "interrupted playback at {failures:?} Hz"
    );
}
