use echolab_board::flac::{BLOCK, Decoder, Invalid, StreamInfo, Workspace, index_prefix};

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
    let mut decoder = Decoder::new(info);
    let mut work = Box::new(Workspace::ZERO);
    let mut stage = [0; 512];
    let mut result = Vec::new();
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
        let n = decoder.output(&work, &mut stage[..output_bytes]);
        result.extend(stage[..n].chunks_exact(4).map(|p| {
            [
                i16::from_le_bytes([p[0], p[1]]),
                i16::from_le_bytes([p[2], p[3]]),
            ]
        }));
    }
    assert_eq!(result.len(), info.output_frames() as usize);
    Ok(result)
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
        assert!(index_prefix(short, len as u32).is_none() || len > 42);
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
    let encoded = include_bytes!("../hello/fixtures/pulse.flac");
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
