use opendac_board::flac::{BLOCK, Decoder, IndexScan, Invalid, StreamInfo, Workspace};
fn catalog_accepts(data: &[u8], size: u32) -> bool {
    let mut scan = IndexScan::EMPTY;
    while let Some(offset) = scan.next_sector() {
        let offset = offset as usize;
        let Some(sector) = data.get(offset..data.len().min(offset + 512)) else {
            return false;
        };
        scan.read_sector(sector, size);
    }
    scan.tags().is_some()
}

const REFERENCE: &[u8] = include_bytes!("fixtures/stereo-44k1-24.flac");

fn decode(data: &[u8]) -> Result<Vec<[i16; 2]>, Invalid> {
    decode_fragmented(data, 23, 44)
}

fn decode_fragmented(
    data: &[u8],
    sector_bytes: usize,
    output_bytes: usize,
) -> Result<Vec<[i16; 2]>, Invalid> {
    let info = StreamInfo::parse(data).ok_or(Invalid)?;
    let mut stage = [0; 512];
    let mut result = Vec::new();
    decode_into(data, sector_bytes, Decoder::new(info), |decoder, work| {
        let n = decoder.output(work, &mut stage[..output_bytes]);
        result.extend(stage[..n].chunks_exact(4).map(|p| {
            [
                i16::from_le_bytes([p[0], p[1]]),
                i16::from_le_bytes([p[2], p[3]]),
            ]
        }));
    })?;
    assert_eq!(result.len(), info.output_frames() as usize);
    Ok(result)
}

fn decode_into<const NATIVE: bool>(
    data: &[u8],
    sector_bytes: usize,
    mut decoder: Decoder<NATIVE>,
    mut drain: impl FnMut(&mut Decoder<NATIVE>, &Workspace),
) -> Result<(), Invalid> {
    let mut work = Box::new(Workspace::ZERO);
    loop {
        let i = decoder.offset() as usize;
        let header = data.get(i..i + 4).ok_or(Invalid)?;
        if decoder.advance_metadata(header.try_into().unwrap(), data.len() as u32)? {
            break;
        }
    }
    let mut next_read = decoder.offset() as usize;
    let mut pending = true;
    while !decoder.finished() {
        if decoder.needs_frame() {
            decoder.step(&mut work, data.len() as u32, |offset, dst| {
                let offset = offset as usize;
                assert_eq!(offset, next_read);
                // Simulate a FAT cursor that yields before each source read.
                pending = !pending;
                if !pending {
                    return Ok(0);
                }
                let source = data.get(offset..).ok_or(Invalid)?;
                let n = source
                    .len()
                    .min(dst.len())
                    .min(sector_bytes - offset % sector_bytes);
                dst[..n].copy_from_slice(&source[..n]);
                next_read += n;
                Ok(n)
            })?;
        }
        drain(&mut decoder, &work);
    }
    Ok(())
}

#[test]
fn reference_encoder_pcm_and_resampling_are_exact_across_frames() {
    let pcm = decode(REFERENCE).unwrap();
    let sample = |i: usize| {
        [
            17001 - (i % 61) as i32 * 379,
            -19003 + (i % 29) as i32 * 557,
        ]
    };
    assert_eq!(pcm.len(), 443);
    for (i, actual) in pcm.into_iter().enumerate() {
        let (a, fraction) = (i * 147 / 160, (i * 147 % 160) as i32);
        let b = sample((a + 1).min(406));
        let expected = sample(a);
        assert_eq!(
            actual,
            core::array::from_fn(|ch| {
                (expected[ch] + (b[ch] - expected[ch]) * fraction / 160) as i16
            }),
            "output frame {i}"
        );
    }
}

#[test]
fn corrupt_and_truncated_streams_fail() {
    for len in [0, 4, 41, 42, REFERENCE.len() - 1] {
        let short = &REFERENCE[..len];
        assert!(decode(short).is_err());
        assert!(!catalog_accepts(short, len as u32) || len > 42);
    }
    let mut corrupt = REFERENCE.to_vec();
    *corrupt.last_mut().unwrap() ^= 1;
    assert_eq!(decode(&corrupt), Err(Invalid));

    let mut oversized = REFERENCE.to_vec();
    oversized[10..12].copy_from_slice(&(BLOCK as u16 + 1).to_be_bytes());
    assert_eq!(decode(&oversized), Err(Invalid));
}

#[test]
fn a_long_rice_quotient_survives_input_and_cpu_yields() {
    // Fixed predictor order zero and Rice parameter zero. The first folded
    // residual has 131,074 leading zero bits, yet the entire frame fits.
    let pcm = decode(include_bytes!("fixtures/long-rice.flac")).unwrap();
    assert_eq!(pcm.len(), 16);
    assert_eq!(pcm[0], [256, 0]);
    assert!(pcm[1..].iter().all(|&frame| frame == [0; 2]));
}

#[test]
fn predictor_prefetch_preserves_pcm_and_crc_at_short_read_boundaries() {
    let expected = decode(REFERENCE).unwrap();
    for sector_bytes in [1, 2, 79, 80, 81, 512] {
        let actual = decode_fragmented(REFERENCE, sector_bytes, 7).unwrap();
        assert_eq!(actual, expected, "source fragment size {sector_bytes}");
    }
    let mut corrupt = REFERENCE.to_vec();
    let end = corrupt.len() - 1;
    corrupt[end] ^= 0x40;
    assert_eq!(decode_fragmented(&corrupt, 1, 7), Err(Invalid));
}

#[test]
fn native_48k_output_copies_exact_frames_across_short_buffers() {
    let encoded = include_bytes!("fixtures/pulse.flac");
    let pcm = decode_fragmented(encoded, 509, 7).unwrap();
    assert_eq!(pcm.len(), 12_289);
    for (i, frame) in pcm.into_iter().enumerate() {
        assert_eq!(
            frame,
            [
                12_000 - 291 * (i % 83) as i16,
                -10_000 + 463 * (i % 43) as i16
            ],
            "output frame {i}"
        );
    }
}

#[test]
fn cd_lpc_orders_preserve_resampled_pcm_with_fragmented_io() {
    let encoded = include_bytes!("fixtures/cd_audio.flac");
    // The fixture exercises LPC orders 5 through 8 with both independent
    // stereo and mid-side blocks. The checksum is from libFLAC PCM followed
    // by the reference 44.1-to-48 kHz interpolation.
    let pcm = decode_fragmented(encoded, 79, 67).unwrap();
    assert_eq!(pcm.len(), 62_416);
    let checksum = pcm
        .iter()
        .flatten()
        .flat_map(|sample| sample.to_le_bytes())
        .fold(2_166_136_261u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
        });
    assert_eq!(checksum, 0x3287_bace);
    for source_bytes in [80, 81, 82, 512] {
        let actual = decode_fragmented(encoded, source_bytes, 111).unwrap();
        assert_eq!(actual, pcm, "source fragment size {source_bytes}");
    }
    let mut corrupt = encoded.to_vec();
    *corrupt.last_mut().unwrap() ^= 1;
    assert_eq!(decode_fragmented(&corrupt, 82, 111), Err(Invalid));
}

fn crc(bytes: &[u8], polynomial: u16, high_bit: u16) -> u16 {
    let mut crc = 0;
    for &byte in bytes {
        crc ^= u16::from(byte) * (high_bit >> 7);
        for _ in 0..8 {
            let feedback = if crc & high_bit != 0 { polynomial } else { 0 };
            crc = (crc << 1) ^ feedback;
        }
    }
    crc
}

fn stereo_frame(depth: usize, subframes: impl FnOnce(&mut dyn FnMut(u32, usize))) -> Vec<u8> {
    stereo_frame_with_mode(depth, 1, subframes)
}

fn stereo_frame_with_mode(
    depth: usize,
    mode: u8,
    subframes: impl FnOnce(&mut dyn FnMut(u32, usize)),
) -> Vec<u8> {
    let mut data = REFERENCE[..42].to_vec();
    data[4] = 128; // STREAMINFO is the last metadata block.
    data[8..12].copy_from_slice(&[2, 0, 2, 0]);
    let config = (48_000u64 << 44) | (1 << 41) | ((depth as u64 - 1) << 36) | 512;
    data[18..26].copy_from_slice(&config.to_be_bytes());
    append_stereo_frame(&mut data, 0, 10, mode, subframes);
    data
}

fn append_stereo_frame(
    data: &mut Vec<u8>,
    number: u8,
    rate_code: u8,
    mode: u8,
    subframes: impl FnOnce(&mut dyn FnMut(u32, usize)),
) {
    let mut frame = vec![0xff, 0xf8, 0x90 | rate_code, mode << 4, number];
    frame.push(crc(&frame, 7, 128) as u8);
    let mut bit = frame.len() * 8;
    let mut put = |value: u32, count: usize| {
        for shift in (0..count).rev() {
            if bit % 8 == 0 {
                frame.push(0);
            }
            frame[bit / 8] |= ((value >> shift) as u8 & 1) << (7 - bit % 8);
            bit += 1;
        }
    };
    subframes(&mut put);
    frame.extend(crc(&frame, 0x8005, 0x8000).to_be_bytes());
    data.extend(frame);
}

#[test]
fn short_rice_runs_yield_and_resume_at_partition_and_channel_boundaries() {
    // Each fixed-order-zero channel has one dense Rice partition followed by
    // a partition whose first residual needs multiple bounded unary reads.
    let data = stereo_frame(16, |put| {
        for _ in 0..2 {
            put(16, 8); // Fixed order zero.
            put(1, 6); // Rice method zero, partition order one.
            put(0, 4);
            for _ in 0..256 {
                put(1, 1);
            }
            put(0, 4);
            for _ in 0..600 {
                put(0, 1);
            }
            for _ in 0..256 {
                put(1, 1);
            }
        }
    });
    let mut expected = vec![[0, 0]; 512];
    expected[256] = [300, 300];
    for fragment in [1, 19, 80, 81, 512] {
        assert_eq!(decode_fragmented(&data, fragment, 7).unwrap(), expected);
    }
    for tail in 1..=5 {
        assert_eq!(decode(&data[..data.len() - tail]), Err(Invalid));
    }
}

#[test]
fn high_lpc_orders_preserve_pcm_and_reject_out_of_range_samples() {
    for order in 9..=32 {
        for (depth, scale) in [(16, 1), (24, 128)] {
            for overflow in [false, true] {
                let mut expected = vec![[0; 2]; 512];
                let data = stereo_frame(depth, |put| {
                    let mut coeff = vec![scale; order];
                    coeff[0] = (65 - order as i64) * scale;
                    let shift = 6 + if depth == 24 { 7 } else { 0 };
                    let limit = 1i64 << (depth - 1);
                    for channel in 0..2 {
                        put((2 * (31 + order)) as u32, 8);
                        let sign = if channel == 0 { 1 } else { -1 };
                        let mut samples = Vec::new();
                        for i in 0..order {
                            let sample = sign * (limit - 256 - i as i64 * 3);
                            samples.push(sample);
                            put(sample as u32, depth);
                        }
                        put(14, 4); // 15-bit coefficient precision.
                        put(shift, 5);
                        for &tap in &coeff {
                            put(tap as u32, 15);
                        }
                        put(1, 6); // Rice method zero, partition order one.
                        for i in order..512 {
                            let k = if i < 256 { 2 } else { 7 };
                            if i == order || i == 256 {
                                put(k as u32, 4);
                            }
                            let residual = if i == 400 && overflow {
                                sign * 1024
                            } else {
                                (i % 11) as i64 - 4
                            };
                            let folded = ((residual << 1) ^ (residual >> 63)) as u32;
                            for _ in 0..folded >> k {
                                put(0, 1);
                            }
                            put(1, 1);
                            put(folded, k);
                            let sum = coeff
                                .iter()
                                .zip(samples.iter().rev())
                                .map(|(tap, sample)| tap * sample)
                                .sum::<i64>();
                            samples.push((sum >> shift) + residual);
                        }
                        for (frame, sample) in expected.iter_mut().zip(samples) {
                            frame[channel] = (sample >> (depth - 16)) as i16;
                        }
                    }
                });
                for fragment in [1, 79, 81, 512] {
                    let actual = decode_fragmented(&data, fragment, 19);
                    if overflow {
                        assert_eq!(actual, Err(Invalid), "order {order}, depth {depth}");
                    } else {
                        assert_eq!(
                            actual.as_ref(),
                            Ok(&expected),
                            "order {order}, depth {depth}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn maximum_lpc_prelude_matches_native_and_resampled_reference_to_eof() {
    let source: Vec<_> = (0..1024)
        .map(|i| [8_380_000 + 277 * (i % 13), -8_380_000 + 113 * (i % 17)])
        .collect();
    let verbatim = high_rate(44_100, 24, &source, 512);
    let mut data = verbatim[..42].to_vec();
    for (number, chunk) in source.chunks_exact(512).enumerate() {
        append_stereo_frame(&mut data, number as u8, 9, 8, |put| {
            // Left-side stereo. The side channel needs the full 25 bits.
            // The shorter left predictor also checks that zero padding
            // does not retain the previous frame's side coefficients.
            for (channel, order) in [(0, if number == 0 { 31 } else { 3 }), (1, 32)] {
                let sample = |i: usize| chunk[i][0] - if channel == 1 { chunk[i][1] } else { 0 };
                put(2 * (31 + order) as u32, 8);
                for i in 0..order {
                    put(sample(i) as u32, 24 + channel);
                }
                put(14, 4); // Maximum coefficient precision.
                put(13, 5);
                for tap in 1..=order {
                    let coeff = if order == 3 {
                        8192 * u32::from(tap == order)
                    } else {
                        4096 * u32::from(tap == 4 || tap == order)
                    };
                    put(coeff, 15);
                }
                let residual = |i| {
                    let oldest = sample(i - order);
                    let prediction = if order == 3 {
                        oldest
                    } else {
                        (oldest + sample(i - 4)) >> 1
                    };
                    sample(i) - prediction
                };
                put(0b01_0001, 6); // Rice2, two partitions.
                put(31, 5); // Escape.
                put(31, 5); // Maximum raw width.
                for i in order..256 {
                    put(residual(i) as u32, 31);
                }
                put(14, 5);
                for i in 256..512 {
                    let residual = residual(i);
                    let folded = ((residual << 1) ^ (residual >> 31)) as u32;
                    assert!(folded < 1 << 14);
                    put((1 << 14) | folded, 15);
                }
            }
        });
    }

    let resampled = decode(&verbatim).unwrap();
    let info = StreamInfo::parse(&data).unwrap();
    for fragment in [1, 80, 164, 165, 166, 512] {
        assert_eq!(decode_fragmented(&data, fragment, 19).unwrap(), resampled);
        let mut pos = 0;
        decode_into(
            &data,
            fragment,
            Decoder::new_native(info),
            |decoder, work| {
                let mut slots = [[0; 2]; 19];
                let n = decoder.output_i2s32(work, &mut slots);
                for (actual, expected) in slots[..n].iter().zip(&source[pos..pos + n]) {
                    assert_eq!(*actual, expected.map(|sample| sample << 8));
                }
                pos += n;
            },
        )
        .unwrap();
        assert_eq!(pos, source.len());
    }

    // Truncate in the first subframe's warm-up data, coefficients, and
    // residuals, then at the stream footer after one complete frame.
    for len in [49, 140, 180, 250, data.len() - 1] {
        assert_eq!(decode_fragmented(&data[..len], 1, 19), Err(Invalid));
    }
}

#[test]
fn high_lpc_rejects_malformed_preludes() {
    for (precision, shift, residual_header) in [
        (15, 0, 0),        // Reserved coefficient precision.
        (0, 31, 0),        // Negative prediction shift.
        (0, 0, 0b10_0000), // Reserved Rice method.
        (0, 0, 0b00_0100), // Partition length equal to predictor order.
        (0, 0, 0b00_0101), // Partition length smaller than predictor order.
    ] {
        let data = stereo_frame(24, |put| {
            put(126, 8);
            for _ in 0..32 {
                put(0, 24);
            }
            put(precision, 4);
            put(shift, 5);
            for _ in 0..32 {
                put(0, 1);
            }
            put(residual_header, 6);
        });
        let info = StreamInfo::parse(&data).unwrap();
        assert_eq!(decode_fragmented(&data, 1, 19), Err(Invalid));
        let result = decode_into(&data, 1, Decoder::new_native(info), |decoder, work| {
            assert_eq!(decoder.output_i2s32(work, &mut [[0; 2]; 19]), 0);
        });
        assert_eq!(result, Err(Invalid));
    }
}

#[test]
fn wide_lpc_prediction_cannot_wrap_into_sample_range() {
    let data = stereo_frame(24, |put| {
        for _ in 0..2 {
            put(126, 8); // LPC order 32.
            for _ in 0..32 {
                put(1 << 22, 24);
            }
            put(11, 4); // 12-bit coefficient precision.
            put(0, 5); // No scaling: the first prediction is 2^32.
            put(1024, 12);
            for _ in 1..32 {
                put(0, 12);
            }
            put(0, 10); // Rice method, partition order and parameter zero.
            for _ in 32..512 {
                put(1, 1);
            }
        }
    });
    assert_eq!(decode_fragmented(&data, 512, 19), Err(Invalid));
}

#[test]
#[ignore = "requires local card samples in target/hires"]
fn hires_card_samples() {
    for rate in [88200, 96000] {
        let path = format!("{}/../target/hires/{rate}.flac", env!("CARGO_MANIFEST_DIR"));
        let data = std::fs::read(path).unwrap();
        assert!(catalog_accepts(&data, data.len() as u32));
        let info = StreamInfo::parse(&data).unwrap();
        assert_eq!(info.rate, rate);
        let pcm = decode_fragmented(&data, 512, 256).unwrap();
        assert!(pcm.iter().flatten().any(|&x| x != 0));
        eprintln!("{rate} Hz: {} output frames", pcm.len());
    }
}

// Native FLAC verbatim blocks with independent stereo channels. Use odd
// lengths so that both the FIR and the output clock straddle boundaries.
fn high_rate(rate: u32, depth: usize, samples: &[[i32; 2]], block: usize) -> Vec<u8> {
    let mut data = REFERENCE[..42].to_vec();
    data[4] = 128;
    data[8..12].copy_from_slice(&(block as u16).to_be_bytes().repeat(2));
    let config =
        (u64::from(rate) << 44) | (1 << 41) | ((depth as u64 - 1) << 36) | samples.len() as u64;
    data[18..26].copy_from_slice(&config.to_be_bytes());
    for (number, chunk) in samples.chunks(block).enumerate() {
        let code = match rate {
            44_100 => 9,
            48_000 => 10,
            88_200 => 1,
            96_000 => 11,
            _ => 0, // Use STREAMINFO to exercise invalid advertised rates.
        };
        let mut frame = vec![0xff, 0xf8, 0x70 | code, 0x10, number as u8];
        frame.extend((chunk.len() as u16 - 1).to_be_bytes());
        frame.push(crc(&frame, 7, 128) as u8);
        for channel in 0..2 {
            frame.push(2);
            for sample in chunk {
                frame.extend(&sample[channel].to_be_bytes()[4 - depth / 8..]);
            }
        }
        frame.extend(crc(&frame, 0x8005, 0x8000).to_be_bytes());
        data.extend(frame);
    }
    data
}

#[test]
fn high_rate_filter_preserves_timing_and_rejects_aliases() {
    assert_eq!(size_of::<Workspace>(), 37 * 1024);
    for rate in [88200, 96000] {
        let tone =
            |hz: f64, t: f64| (20000.0 * (std::f64::consts::TAU * hz * t).sin()).round() as i16;
        let samples: Vec<_> = (0..4609)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                [i32::from(tone(1000., t)), i32::from(tone(33000., t))]
            })
            .collect();
        let wide: Vec<_> = samples.iter().map(|frame| frame.map(|s| s << 8)).collect();
        let data = high_rate(rate, 24, &wide, BLOCK);
        assert!(catalog_accepts(&data, data.len() as u32));
        let pcm = decode_fragmented(&data, 512, 256).unwrap();
        assert_eq!(pcm.len(), (samples.len() * 48000).div_ceil(rate as usize));
        let short = high_rate(rate, 16, &samples, 97);
        assert_eq!(decode_fragmented(&short, 1, 7).unwrap(), pcm);
        for (i, &[left, right]) in pcm.iter().enumerate().take(pcm.len() - 10).skip(10) {
            assert!(
                left.abs_diff(tone(1000., i as f64 / 48000.)) < 25,
                "{rate} frame {i}"
            );
            assert!(right.unsigned_abs() < 25, "{rate} frame {i}, alias {right}");
        }
    }
}

#[test]
fn high_rate_short_frames_preserve_dc_and_reject_mismatched_headers() {
    for rate in [88200, 96000] {
        let mut data = high_rate(rate, 24, &[[i32::from(i16::MAX) << 8, -8388608]; 33], 16);
        assert!(
            decode(&data)
                .unwrap()
                .iter()
                .all(|&p| p == [i16::MAX, i16::MIN])
        );
        data[44] ^= 10; // swap 88.2 and 96 kHz, keeping header CRC valid
        data[49] = crc(&data[42..49], 7, 128) as u8;
        // The frame CRC also covers the header.
        let end = 50 + 2 * (1 + 16 * 3);
        let checksum = crc(&data[42..end], 0x8005, 0x8000);
        data[end..end + 2].copy_from_slice(&checksum.to_be_bytes());
        assert_eq!(decode(&data), Err(Invalid));
    }
    let data = high_rate(192000, 24, &[[0; 2]; 16], 16);
    assert!(!catalog_accepts(&data, data.len() as u32));
}

#[test]
fn native_rate_preserves_all_source_bits_and_frames() {
    for rate in [44_100, 48_000, 88_200, 96_000] {
        for depth in [16, 24] {
            let limit = 1i32 << (depth - 1);
            let source: Vec<_> = (0..161)
                .map(|i| [limit - 1 - 257 * i, -limit + 259 * i])
                .collect();
            let data = high_rate(rate, depth, &source, 32);
            let info = StreamInfo::parse(&data).unwrap();
            assert_eq!(info.rate, rate);
            assert_eq!(info.bits_per_sample(), depth as u32);
            assert_eq!(info.source_frames(), Some(source.len() as u64));
            for fragment in [1, 79, 512] {
                let mut pos = 0;
                decode_into(
                    &data,
                    fragment,
                    Decoder::new_native(info),
                    |decoder, work| {
                        assert_eq!(decoder.output_i2s32(work, &mut []), 0);
                        let mut slots = [[1; 2]; 7];
                        let n = decoder.output_i2s32(work, &mut slots);
                        for (actual, expected) in slots[..n].iter().zip(&source[pos..pos + n]) {
                            assert_eq!(*actual, expected.map(|sample| sample << (32 - depth)));
                        }
                        assert!(slots[n..].iter().all(|slot| *slot == [1; 2]));
                        pos += n;
                    },
                )
                .unwrap();
                assert_eq!(pos, source.len());
            }
        }
    }
}

#[test]
fn native_fixed_one_preserves_pcm_and_checks_both_depth_limits() {
    for (depth, mode) in [(16, 1), (24, 1), (24, 8)] {
        let limit = 1i32 << (depth - 1);
        let side_limit = if mode == 8 { 2 * limit } else { limit };
        let source: Vec<_> = (0..512)
            .map(|i| {
                let delta = 7 * (i % 2);
                let left = limit - 1 - delta;
                let other = if mode == 8 {
                    side_limit - 1 - delta
                } else {
                    -side_limit + delta
                };
                [left, if mode == 8 { left - other } else { other }]
            })
            .collect();
        let mut header = high_rate(96_000, depth, &source, 512);
        header.truncate(42);
        for invalid_channel in [None, Some(0), Some(1)] {
            let mut data = header.clone();
            append_stereo_frame(&mut data, 0, 11, mode, |put| {
                for ch in 0..2 {
                    let positive = ch == 0 || mode == 8;
                    let limit = if ch == 0 { limit } else { side_limit };
                    let warmup = if positive { limit - 1 } else { -limit };
                    put(18, 8); // Fixed order one.
                    put(warmup as u32, depth + usize::from(ch == 1 && mode == 8));
                    put(0b01_0001, 6); // Rice2, two partitions.
                    put(4, 5);
                    for i in 1..256 {
                        let mut residual = if (i % 2 == 0) == positive { 7 } else { -7 };
                        if invalid_channel == Some(ch) && i == 200 {
                            residual += if positive { 1 } else { -1 };
                        }
                        let folded = ((residual << 1) ^ (residual >> 31)) as u32;
                        put(1, (folded >> 4) as usize + 1);
                        put(folded, 4);
                    }
                    put(31, 5); // Escape partition.
                    put(4, 5);
                    for i in 256..512 {
                        let residual = if (i % 2 == 0) == positive { 7 } else { -7 };
                        put(residual as u32, 4);
                    }
                }
            });
            for fragment in [1, 79, 512] {
                let mut pos = 0;
                let info = StreamInfo::parse(&data).unwrap();
                let result = decode_into(&data, fragment, Decoder::new_native(info), |d, work| {
                    let mut slots = [[0; 2]; 17];
                    let n = d.output_i2s32(work, &mut slots);
                    for (actual, expected) in slots[..n].iter().zip(&source[pos..pos + n]) {
                        assert_eq!(*actual, expected.map(|sample| sample << (32 - depth)));
                    }
                    pos += n;
                });
                if invalid_channel.is_some() {
                    assert_eq!(result, Err(Invalid));
                    assert_eq!(pos, 0);
                } else {
                    assert_eq!(result, Ok(()));
                    assert_eq!(pos, source.len());
                }
            }
        }
    }
}

#[test]
fn native_slots_restore_wasted_bits_and_stereo_at_full_depth() {
    for (mode, channels, wasted, expected) in [
        (8, [8_388_607, 16_777_215], [0, 0], [8_388_607, -8_388_608]),
        (9, [-16_777_215, 8_388_607], [0, 0], [-8_388_608, 8_388_607]),
        (10, [0, 16_777_214], [2, 1], [8_388_607, -8_388_607]),
        (10, [-1, 16_777_215], [0, 0], [8_388_607, -8_388_608]),
    ] {
        let data = stereo_frame_with_mode(24, mode, |put| {
            for (ch, (sample, wasted)) in channels.into_iter().zip(wasted).enumerate() {
                let side = if mode == 9 { ch == 0 } else { ch == 1 };
                put(u32::from(wasted != 0), 8); // Constant subframe.
                if wasted != 0 {
                    put(1, wasted);
                }
                put((sample >> wasted) as u32, 24 + usize::from(side) - wasted);
            }
        });
        let info = StreamInfo::parse(&data).unwrap();
        let mut count = 0;
        decode_into(&data, 19, Decoder::new_native(info), |decoder, work| {
            let mut slots = [[0; 2]; 17];
            let n = decoder.output_i2s32(work, &mut slots);
            assert!(
                slots[..n]
                    .iter()
                    .all(|&frame| frame == expected.map(|x| x << 8))
            );
            count += n;
        })
        .unwrap();
        assert_eq!(count, 512);
    }
}

#[test]
fn native_output_withholds_a_corrupt_or_out_of_range_frame() {
    let mut corrupt = high_rate(96000, 24, &[[257, -257]; 16], 16);
    *corrupt.last_mut().unwrap() ^= 1;
    let invalid_stereo = stereo_frame_with_mode(24, 8, |put| {
        put(0, 8);
        put(8_388_607, 24);
        put(0, 8);
        put(u32::MAX, 25); // Side = -1, which makes right = 8,388,608.
    });
    for data in [&corrupt, &invalid_stereo] {
        let info = StreamInfo::parse(data).unwrap();
        let result = decode_into(data, 1, Decoder::new_native(info), |decoder, work| {
            assert_eq!(decoder.output_i2s32(work, &mut [[0; 2]; 16]), 0);
        });
        assert_eq!(result, Err(Invalid));
    }
}

#[test]
#[ignore = "requires the two original FLACs in target/hires and libFLAC CLI"]
fn native_hires_card_samples_match_libflac() {
    use std::io::{BufReader, Read};
    use std::process::{Command, Stdio};

    for (rate, expected_frames) in [(88200, 14_985_173), (96000, 16_416_000)] {
        let path = format!("{}/../target/hires/{rate}.flac", env!("CARGO_MANIFEST_DIR"));
        let data = std::fs::read(&path).unwrap();
        let info = StreamInfo::parse(&data).unwrap();
        assert_eq!(info.rate, rate);
        assert_eq!(info.bits_per_sample(), 24);
        assert_eq!(info.source_frames(), Some(expected_frames));
        let mut reference = Command::new("flac")
            .args([
                "--silent",
                "--decode",
                "--stdout",
                "--force-raw-format",
                "--endian=little",
                "--sign=signed",
            ])
            .arg(path)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut raw = BufReader::new(reference.stdout.take().unwrap());
        let mut bytes = [0; 127 * 6];
        let mut slots = [[0; 2]; 127];
        let mut offset = 0;
        decode_into(&data, 512, Decoder::new_native(info), |decoder, work| {
            let n = decoder.output_i2s32(work, &mut slots);
            let pcm = &mut bytes[..n * 6];
            raw.read_exact(pcm).unwrap();
            for (i, (frame, p)) in slots[..n].iter().zip(pcm.chunks_exact(6)).enumerate() {
                assert_eq!(
                    *frame,
                    [
                        i32::from_le_bytes([0, p[0], p[1], p[2]]),
                        i32::from_le_bytes([0, p[3], p[4], p[5]]),
                    ],
                    "{rate} Hz, source frame {}",
                    offset + i as u64
                );
            }
            offset += n as u64;
        })
        .unwrap();
        assert_eq!(raw.read(&mut [0]).unwrap(), 0);
        assert!(reference.wait().unwrap().success());
        assert_eq!(offset, expected_frames);
        eprintln!("{rate} Hz: {offset} native frames matched libFLAC");
    }
}

#[test]
#[ignore = "requires OPEN_DAC_LATE_FLAC to name the read-only Hozier sample"]
fn late_comments_on_the_source_share() {
    use std::io::{Read, Seek, SeekFrom};

    let path = std::env::var_os("OPEN_DAC_LATE_FLAC").unwrap();
    let mut file = std::fs::File::open(path).unwrap();
    let size = u32::try_from(file.metadata().unwrap().len()).unwrap();
    let mut scan = IndexScan::EMPTY;
    let mut stage = [0; 512];
    let mut offsets = Vec::new();
    while let Some(offset) = scan.next_sector() {
        offsets.push(offset);
        file.seek(SeekFrom::Start(u64::from(offset))).unwrap();
        let n = (size - offset).min(512) as usize;
        file.read_exact(&mut stage[..n]).unwrap();
        scan.read_sector(&stage[..n], size);
    }
    let tags = scan.tags().unwrap();
    assert_eq!(offsets, [0, 512]);
    assert_eq!(
        (tags.title, tags.artist, tags.album),
        ("Too Sweet", "Hozier", "Unheard")
    );
    assert_eq!(
        (tags.album_artist, tags.disc, tags.track),
        ("Hozier", Some(1), Some(1))
    );
}

#[test]
fn catalog_rejects_bad_block_lengths_and_bounds_metadata_seeks() {
    let mut data = include_bytes!("fixtures/cd_audio.flac")[..42].to_vec();
    data[4] = 0;
    data.extend_from_slice(&[6, 0x20, 0, 0]);
    let mut scan = IndexScan::EMPTY;
    scan.read_sector(&data, 0x20_0000);
    assert_eq!(scan.next_sector(), None);
    assert!(scan.tags().is_none());

    scan.reset();
    scan.read_sector(&data, 0x30_0000);
    assert_eq!(scan.next_sector(), None);
    assert_eq!(scan.tags(), Some(Default::default()));

    scan.reset();
    data[42..].copy_from_slice(&[0x84, 0, 0, 4]);
    // A malformed Vorbis vendor length is local to comments.
    data.extend_from_slice(&u32::MAX.to_le_bytes());
    data.push(0xff);
    scan.read_sector(&data, data.len() as u32);
    assert_eq!(scan.next_sector(), None);
    assert_eq!(scan.tags(), Some(Default::default()));
}
