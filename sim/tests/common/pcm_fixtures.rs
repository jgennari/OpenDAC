/// Decode the pinned FFmpeg output as native PCM, then apply the documented
/// linear interpolation for rates the Nano plays at 48 kHz.
pub fn mp3_reference(name: &str, channels: usize, source_rate: usize) -> Vec<i16> {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/nano/testdata")
            .join(format!("{name}.s16le")),
    )
    .unwrap_or_else(|error| panic!("read {name} PCM reference: {error}"));
    assert!(bytes.len().is_multiple_of(channels * 2));
    let pcm: Vec<_> = bytes
        .chunks_exact(2)
        .map(|sample| i32::from(i16::from_le_bytes(sample.try_into().unwrap())))
        .collect();
    let output_rate = if source_rate == 44_100 {
        44_100
    } else {
        48_000
    };
    let input_frames = pcm.len() / channels;
    let output_frames = (input_frames * output_rate).div_ceil(source_rate);
    (0..output_frames)
        .flat_map(|frame| {
            let phase = frame * source_rate;
            let at = phase / output_rate;
            let next = (at + 1).min(input_frames - 1);
            let fraction = (phase % output_rate) as i32;
            [0, channels - 1].map(|channel| {
                let a = pcm[at * channels + channel];
                let b = pcm[next * channels + channel];
                (a + (b - a) * fraction / output_rate as i32) as i16
            })
        })
        .collect()
}

pub fn wav_fixture(frames: usize, rate: u32) -> (Vec<u8>, Vec<u32>) {
    let data_size = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes()); // PCM
    wav.extend(2_u16.to_le_bytes()); // stereo
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 4).to_le_bytes());
    wav.extend(4_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_size.to_le_bytes());
    let mut expected = Vec::with_capacity(frames * 2);
    for frame in 0..frames {
        let (left, right) = if frame % 240 < 120 {
            (2048i16, -1024i16)
        } else {
            (-2048i16, 1024i16)
        };
        wav.extend(left.to_le_bytes());
        wav.extend(right.to_le_bytes());
        expected.push(((i32::from(left)) << 16) as u32);
        expected.push(((i32::from(right)) << 16) as u32);
    }
    (wav, expected)
}
