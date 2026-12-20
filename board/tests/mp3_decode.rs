#![cfg(feature = "live-player")]

use echolab_board::mp3::{Decoder, Invalid, Workspace, audio_start, index_prefix};

const PULSE: &[u8] = include_bytes!("fixtures/mp3-pulse.mp3");
const MONO: &[u8] = include_bytes!("fixtures/mp3-mono.mp3");
const CRC_128: &[u8] = include_bytes!("fixtures/mp3-crc-128.mp3");
const CRC_192: &[u8] = include_bytes!("fixtures/mp3-crc-192.mp3");

fn decode(file: &[u8]) -> Result<(Vec<[i16; 2]>, u32, u32), Invalid> {
    let size = file.len() as u32;
    let offset = audio_start(file.get(..512).unwrap_or(file), size).ok_or(Invalid)?;
    let mut decoder = Decoder::new(offset);
    let mut work = Box::new(Workspace::EMPTY);
    let mut stage = [0; 64];
    let mut frames = Vec::new();
    let mut checkpoints = 0;
    let mut polls = 0;
    while !decoder.finished() {
        if decoder.needs_frame() {
            decoder.step(
                &mut work,
                size,
                |offset, dst| {
                    polls += 1;
                    if polls % 5 == 0 {
                        return Ok(0);
                    }
                    let offset = offset as usize;
                    let len = dst.len().min(512 - offset % 512).min(71);
                    dst[..len].copy_from_slice(&file[offset..offset + len]);
                    Ok(len)
                },
                0,
                || checkpoints += 1,
            )?;
        } else {
            let len = decoder.output(&work, &mut stage);
            frames.extend(stage[..len].chunks_exact(4).map(|b| {
                [
                    i16::from_le_bytes([b[0], b[1]]),
                    i16::from_le_bytes([b[2], b[3]]),
                ]
            }));
        }
    }
    Ok((frames, decoder.duration().ok_or(Invalid)?, checkpoints))
}

#[test]
fn tagged_vbr_stereo_matches_duration_and_original_frequencies() {
    let tags = index_prefix(&PULSE[..512], PULSE.len() as u32).unwrap();
    assert_eq!(tags.title, "MPEG PULSE");
    assert_eq!(tags.artist, "Fixture Artist");
    assert_eq!(tags.album, "Fixture Album");
    assert_eq!(tags.album_artist, "Fixture Group");
    assert_eq!(tags.track, Some(7));
    assert_eq!(tags.disc, Some(2));
    let (pcm, duration, checkpoints) = decode(PULSE).unwrap();
    assert_eq!(duration, 29_760);
    assert_eq!(pcm.len(), duration as usize);
    assert!(checkpoints > 1000);
    for (channel, frequency) in [(0, 440.0), (1, 660.0)] {
        let mut dot = 0.0;
        let mut power = 0.0;
        let mut reference = 0.0;
        for (i, stereo) in pcm.iter().enumerate().skip(480).take(24_000) {
            let sample = f64::from(stereo[channel]);
            let sine = (std::f64::consts::TAU * frequency * i as f64 / 48000.0).sin();
            dot += sample * sine;
            power += sample * sample;
            reference += sine * sine;
        }
        assert!(dot / (power * reference).sqrt() > 0.94);
    }
    assert_eq!(pcm_checksum(&pcm), 0xd25e0bf0);
    assert_eq!(fifo_checksum(&pcm), (4, 0xd6eee664));
}

#[test]
fn mono_cbr_duplicates_channels_and_rejects_truncation() {
    let (pcm, duration, _) = decode(MONO).unwrap();
    assert!(pcm.len() > 6_720 && pcm.len().abs_diff(duration as usize) < 6);
    assert!(pcm.iter().all(|&[left, right]| left == right));
    assert!(pcm.iter().any(|&[left, _]| left > 8000));
    assert_eq!(pcm.len(), 10_032);
    assert_eq!(pcm_checksum(&pcm), 0x31dca4e5);
    assert_eq!(decode(&MONO[..MONO.len() - 5]), Err(Invalid));
    assert_eq!(audio_start(b"ID3\x04\0\0\xff\0\0\0", 1000), None);
    assert_eq!(audio_start(b"ID3\x04\0\0\0\0\0\x20", 20), None);
}

fn checksum(bytes: impl IntoIterator<Item = u8>) -> u32 {
    bytes.into_iter().fold(0x811c9dc5u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
    })
}

fn pcm_checksum(pcm: &[[i16; 2]]) -> u32 {
    checksum(pcm.iter().flatten().flat_map(|sample| sample.to_le_bytes()))
}

fn fifo_checksum(pcm: &[[i16; 2]]) -> (usize, u32) {
    // Model the firmware's 15% playback gain and initial 480-frame ramp.
    let words = pcm
        .iter()
        .enumerate()
        .flat_map(|(i, stereo)| {
            let gain = (15 * 32768 / 100) * (i + 1).min(480) as i32 / 480;
            stereo.map(|sample| (i32::from(sample) * gain / 32768) << 14)
        })
        .collect::<Vec<_>>();
    let first = words.iter().position(|&word| word != 0).unwrap();
    (
        first,
        checksum(words.iter().flat_map(|word| word.to_le_bytes())),
    )
}

#[test]
fn crc_protected_cbr_tracks_match_host_goldens_and_fifo_words() {
    for (name, fixture, raw_hash, fifo_hash) in [
        ("mp3-crc-128.mp3", CRC_128, 0xaa07a50e, 0x56028559),
        ("mp3-crc-192.mp3", CRC_192, 0x1b08925d, 0x90406d5f),
    ] {
        let size = fixture.len() as u32;
        let start = audio_start(&fixture[..512], size).unwrap() as usize;
        assert_eq!(fixture[start + 1] & 1, 0, "CRC protection bit");
        let tags = index_prefix(&fixture[..512], size).unwrap();
        assert_eq!(tags.title, "MPEG PULSE");
        let (pcm, duration, _) = decode(fixture).unwrap();
        assert_eq!(pcm.len(), 144_000);
        assert_eq!(duration, 144_000);
        assert_eq!(pcm_checksum(&pcm), raw_hash);
        assert_eq!(fifo_checksum(&pcm), (4, fifo_hash));

        if let Some(ffmpeg) = std::env::var_os("ECHOLAB_TEST_MP3_FFMPEG") {
            verify_independent(&ffmpeg, name, &pcm);
        }
    }
}

fn verify_independent(ffmpeg: &std::ffi::OsStr, name: &str, actual: &[[i16; 2]]) {
    // Keep FFmpeg's native PCM rate and apply the exact interpolation used
    // by the firmware, so the quality comparison isolates MP3 decoding.
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let reference = std::process::Command::new(ffmpeg)
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(input)
        .args(["-f", "s16le", "-codec:a", "pcm_s16le", "-"])
        .output()
        .unwrap();
    assert!(reference.status.success(), "{:?}", reference.stderr);
    let source: Vec<_> = reference
        .stdout
        .chunks_exact(4)
        .map(|frame| {
            [
                i32::from(i16::from_le_bytes([frame[0], frame[1]])),
                i32::from(i16::from_le_bytes([frame[2], frame[3]])),
            ]
        })
        .collect();
    assert_eq!(source.len(), 3 * 44_100);
    let mut largest = 0;
    let mut error_power = 0.0;
    let mut signal_power = 0.0;
    for (i, stereo) in actual.iter().enumerate() {
        let phase = i * 147;
        let at = phase / 160;
        let fraction = (phase % 160) as i32;
        let a = source[at];
        let b = source[(at + 1).min(source.len() - 1)];
        for c in 0..2 {
            let expected = a[c] + (b[c] - a[c]) * fraction / 160;
            let error = expected - i32::from(stereo[c]);
            largest = largest.max(error.abs());
            error_power += f64::from(error).powi(2);
            signal_power += f64::from(expected).powi(2);
        }
    }
    let ratio = 10.0 * (signal_power / error_power).log10();
    let rms = (error_power / (2 * actual.len()) as f64).sqrt();
    println!("{name}: {ratio:.2} dB signal-to-error, {rms:.3} PCM16 LSB RMS, {largest} LSB max");
    assert!(ratio >= 73.0 && rms <= 1.0 && largest <= 3);
}
