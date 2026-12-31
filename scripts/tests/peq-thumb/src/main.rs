#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use core::hint::black_box;
use opendac::peq::dsp::{Clips, Engine, Preparation};
use opendac::peq::{Band, Profile};

const FRAMES: usize = 256;
#[cfg(not(target_os = "none"))]
const IMAGE: usize = 0x1000;
const PORT: usize = 0x40000;

fn workload(mut marker: impl FnMut(u32), mut capture: impl FnMut(&[[i32; 2]], Clips)) {
    let mut profile = Profile::FLAT;
    for (i, band) in profile.bands.iter_mut().enumerate() {
        *band = Band {
            enabled: true,
            hz: (20 << i).min(20_000),
            gain: 35,
            q: 1000,
            ..Band::NEUTRAL
        };
    }
    let mut preparation = Preparation::new(&profile, 96_000).unwrap();
    let prepared = loop {
        if let Some(prepared) = preparation.poll().unwrap() {
            break prepared;
        }
    };
    for (gain, markers) in [(0, [5, 7]), (-60, [11, 13])] {
        let mut engine = Engine::new();
        engine.reset(&prepared.with_preamp(gain).unwrap());
        let mut pcm = [[1 << 24, -(1 << 24)]; FRAMES];
        for start in markers {
            black_box(&mut pcm);
            marker(start);
            engine.process(&mut pcm);
            marker(start + 1);
            capture(&pcm, engine.take_clips());
        }
    }
}

#[cfg(target_os = "none")]
mod target {
    use super::*;

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
        report(0, 9);
        loop {}
    }

    fn report(offset: usize, word: u32) {
        // This address range is a write-only reporting port in the test bus.
        unsafe { ((PORT + offset) as *mut u32).write_volatile(word) }
    }

    #[unsafe(no_mangle)]
    extern "C" fn _start() -> ! {
        workload(
            |marker| report(0, marker),
            |pcm, clips| {
                for &sample in pcm.as_flattened() {
                    report(4, sample as u32);
                }
                report(4, clips.output);
                report(4, clips.internal);
            },
        );
        verify_sections();
        verify_settled_output();
        report(0, 10);
        loop {}
    }

    fn reference(
        delay: &mut [i64; 2],
        c: [i32; 5],
        bits: u32,
        pcm: &mut [[i32; 2]],
        channel: usize,
    ) -> u32 {
        let [b0, b1, b2, f1, f2] = c.map(i64::from);
        let rail = (1i64 << 29) - 1;
        let mut hits = 0;
        for frame in pcm {
            let x = i64::from(frame[channel]);
            let accum = b0 * x + delay[0];
            let rounded = (accum + (1 << (bits - 1))) >> bits;
            let y = rounded.clamp(-rail, rail);
            let fraction = if y == rounded { accum - (y << bits) } else { 0 };
            hits += u32::from(y != rounded);
            *delay = [b1 * x + f1 * y + delay[1] + fraction, b2 * x + f2 * y];
            frame[channel] = y as i32;
        }
        hits
    }

    fn compare(coeff: [i32; 5], delay: [i64; 2], bits: u32, input: [[i32; 2]; 32], channel: usize) {
        let mut expected = input;
        let mut actual = input;
        let mut expected_delay = delay;
        let mut actual_delay = delay;
        let expected_hits = reference(&mut expected_delay, coeff, bits, &mut expected, channel);
        let mut actual_hits = 0;
        // Include an empty block and partitions that repeatedly save/restore
        // the unbiased state. Check every sample including the other channel.
        for range in [0..0, 0..1, 1..3, 3..6, 6..10, 10..32] {
            actual_hits += opendac_peq_kernel::block(
                &mut actual_delay,
                &coeff,
                bits,
                &mut actual[range],
                channel == 1,
            );
        }
        assert_eq!(actual_hits, expected_hits);
        assert_eq!(actual, expected);
        assert_eq!(actual_delay, expected_delay);
    }

    fn verify_settled_output() {
        let rail = (1 << 29) - 1;
        for shift in [0, 3, 4, 8, 28, 29] {
            for trim in [1, 1 << 28, 1 << 29, (1 << 29) + 1, i32::MAX] {
                let mut words = opendac::peq::dsp::Prepared::BYPASS.render_words();
                if shift != 0 {
                    words[0] = 1 | (shift << 8); // One identity section with stage scaling.
                }
                words[1] = trim;
                let prepared = opendac::peq::dsp::Prepared::from_render_words(&words).unwrap();
                let mut engine = Engine::new();
                engine.reset(&prepared);
                engine.process(&mut [[0; 2]; FRAMES]);
                assert!(engine.settled());
                let limit = i64::from(i32::MAX) << (29 - shift);
                let near_clip = ((limit / i64::from(trim)) << shift)
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                    as i32;
                let input = [
                    [i32::MIN, i32::MAX],
                    [i32::MIN + 1, i32::MAX - 1],
                    [-near_clip, near_clip],
                    [
                        (-near_clip).saturating_sub(1 << shift),
                        near_clip.saturating_add(1 << shift),
                    ],
                    [
                        (-near_clip).saturating_add(1 << shift),
                        near_clip.saturating_sub(1 << shift),
                    ],
                    [-1, 1],
                    [0, 0],
                ];
                let mut expected = input;
                let mut clips = Clips::default();
                for sample in expected.as_flattened_mut() {
                    let scaled = if shift != 0 {
                        let input = *sample >> shift;
                        let bounded = input.clamp(-rail, rail);
                        clips.internal += u32::from(input != bounded);
                        bounded
                    } else {
                        *sample
                    };
                    let output_shift = 29 - shift;
                    let value = (i64::from(scaled) * i64::from(trim)
                        + ((1i64 << output_shift) >> 1))
                        >> output_shift;
                    *sample = value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                    clips.output += u32::from(value != i64::from(*sample));
                }
                let mut actual = input;
                engine.process(&mut actual);
                assert_eq!(actual, expected);
                assert_eq!(engine.take_clips(), clips);
            }
        }
    }

    fn verify_sections() {
        let mut seed = 0x53ba3f21u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as i32
        };
        for bits in 28..=30 {
            let unity = 1i32 << bits;
            let bias = i64::from(unity) / 2;
            let rail = (1i64 << 29) - 1;
            for channel in 0..2 {
                // Test immediately on either side of both rounding and
                // clamping thresholds, including the negative high word
                // that can represent either in-range or clipped samples.
                for boundary in [-rail - 1, -rail, -rail + 1, -1, 0, 1, rail, rail + 1] {
                    for offset in [-1, 0, 1] {
                        let first = (boundary << bits) - bias + offset;
                        compare([0, 0, 0, 0, 0], [first, 0], bits, [[0; 2]; 32], channel);
                    }
                }
                for _ in 0..256 {
                    let coeff = core::array::from_fn(|_| next());
                    let delay = [i64::from(next()) << 27, i64::from(next()) << 27];
                    let pcm = core::array::from_fn(|_| [next() >> 2, next() >> 2]);
                    compare(coeff, delay, bits, pcm, channel);
                }
            }
        }
    }
}

#[cfg(not(target_os = "none"))]
fn main() {
    use opendac_thumb::{Bus, Cpu};

    struct Ram {
        memory: Vec<u8>,
        marker: u32,
        capture: Vec<u32>,
    }

    impl Bus for Ram {
        fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
            let mut bytes = [0; 4];
            bytes[..size as usize]
                .copy_from_slice(&self.memory[address as usize..][..size as usize]);
            Ok(u32::from_le_bytes(bytes))
        }

        fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
            let address = address as usize;
            match address {
                PORT => self.marker = value,
                address if address == PORT + 4 => self.capture.push(value),
                _ => self.memory[address..][..size as usize]
                    .copy_from_slice(&value.to_le_bytes()[..size as usize]),
            }
            Ok(())
        }
    }

    let mut expected = Vec::new();
    workload(
        |_| {},
        |pcm, clips| {
            expected.extend(pcm.as_flattened().iter().map(|&sample| sample as u32));
            expected.extend([clips.output, clips.internal]);
        },
    );
    let mut ram = Ram {
        memory: vec![0; PORT],
        marker: 0,
        capture: Vec::new(),
    };
    let program = std::fs::read(std::env::args_os().nth(1).expect("raw Thumb image path")).unwrap();
    ram.memory[IMAGE..][..program.len()].copy_from_slice(&program);
    let mut cpu = Cpu::new(PORT as u32, IMAGE as u32);
    let mut cycles = 0u64;
    let mut instructions = 0u64;
    let mut start = (0, 0);
    let mut measurements = Vec::new();
    while cycles < 150_000_000 {
        let last = ram.marker;
        cpu.step(&mut ram)
            .unwrap_or_else(|err| panic!("{:x}: {err}", cpu.pc()));
        cycles += u64::from(cpu.cycles());
        instructions += 1;
        if last == ram.marker {
            continue;
        }
        match ram.marker {
            5 | 7 | 11 | 13 => start = (cycles, instructions),
            6 | 8 | 12 | 14 => {
                let delta = (cycles - start.0, instructions - start.1);
                println!(
                    "{}: {} modeled cycles, {} instructions, {:.2} cycles/stereo frame",
                    match ram.marker {
                        6 => "Unity fade-in",
                        8 => "Unity settled",
                        12 => "Non-unity fade-in",
                        14 => "Non-unity settled",
                        _ => unreachable!(),
                    },
                    delta.0,
                    delta.1,
                    delta.0 as f64 / FRAMES as f64,
                );
                measurements.push(delta.0);
            }
            9 => panic!("target panicked"),
            10 => break,
            _ => unreachable!(),
        }
    }
    assert_eq!(
        ram.marker, 10,
        "target did not complete within the cycle limit"
    );
    assert_eq!(
        ram.capture, expected,
        "Thumb and portable render output differ"
    );
    assert_eq!(measurements.len(), 4);
    assert!(
        measurements
            .iter()
            .all(|&cycles| cycles < 1000 * FRAMES as u64)
    );
    println!(
        "Exact PCM and clip counts across all render blocks, plus settled output, section rail, state and partition checks"
    );
}
