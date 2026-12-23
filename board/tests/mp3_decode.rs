#![cfg(feature = "player")]

use opendac_board::mp3::{Decoder, Invalid, Workspace, audio_start};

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
    let scan = scan_id3(PULSE);
    let tags = scan.tags().unwrap();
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
        let scan = scan_id3(fixture);
        let tags = scan.tags().unwrap();
        assert_eq!(tags.title, "MPEG PULSE");
        let (pcm, duration, _) = decode(fixture).unwrap();
        assert_eq!(pcm.len(), 144_000);
        assert_eq!(duration, 144_000);
        assert_eq!(pcm_checksum(&pcm), raw_hash);
        assert_eq!(fifo_checksum(&pcm), (4, fifo_hash));

        if let Some(ffmpeg) = std::env::var_os("OPENDAC_TEST_MP3_FFMPEG") {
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

fn synchsafe_word(value: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((value >> shift) & 127) as u8)
}

fn v24_tag(frames: &[u8], flags: u8) -> Vec<u8> {
    let mut tag = b"ID3\x04\x00".to_vec();
    tag.push(flags);
    tag.extend(synchsafe_word(frames.len()));
    tag.extend(frames);
    if flags & 0x10 != 0 {
        tag.extend(b"3DI\x04\x00");
        tag.push(flags);
        tag.extend(synchsafe_word(frames.len()));
    }
    tag.extend([0xff, 0xfb, 0x90, 0x64]);
    tag
}

fn v24_frame(frames: &mut Vec<u8>, id: &[u8; 4], flags: u8, payload: &[u8]) {
    frames.extend(id);
    frames.extend(synchsafe_word(payload.len()));
    frames.extend([0, flags]);
    frames.extend(payload);
}

fn scan_id3(file: &[u8]) -> opendac_board::mp3::IndexScan {
    let mut scan = opendac_board::mp3::IndexScan::EMPTY;
    while let Some(offset) = scan.next_sector() {
        let offset = offset as usize;
        scan.read_sector(
            &file[offset..(offset + 512).min(file.len())],
            file.len() as u32,
        );
        assert!(scan.next_sector().is_none_or(|next| next as usize > offset));
    }
    scan
}

#[test]
fn id3_v24_extended_header_unicode_and_unusable_frames() {
    let mut frames = vec![0, 0, 0, 6, 1, 0];
    v24_frame(&mut frames, b"TPE1", 0x02, b"\x03Unsynchronized frame");
    v24_frame(&mut frames, b"TALB", 0, &[b'x'; 129]);
    v24_frame(&mut frames, b"TIT2", 0, b"\x01\xff\xfe\x00\xd8");
    v24_frame(
        &mut frames,
        b"TIT2",
        0,
        b"\x01\xfe\xff\x65\xe5\x67\x2c\x00\x00",
    );
    v24_frame(&mut frames, b"TALB", 0, b"\x03\x00Album\x00Another");
    v24_frame(&mut frames, b"TPE1", 0, b"\x00Beyonc\xe9");
    v24_frame(
        &mut frames,
        b"TRCK",
        0,
        b"\x01\xff\xfe\x31\x00\x32\x00\x2f\x00\x32\x00\x30\x00",
    );
    v24_frame(&mut frames, b"TPOS", 0, b"\x02\x00\x32");
    let file = v24_tag(&frames, 0x50);
    let scan = scan_id3(&file);
    let tags = scan.tags().unwrap();
    assert_eq!(tags.title, "日本");
    assert_eq!(tags.artist, "Beyoncé");
    assert_eq!(tags.album, "Album");
    assert_eq!(tags.track, Some(12));
    assert_eq!(tags.disc, Some(2));
}

#[test]
fn id3_walk_stops_at_file_byte_and_frame_bounds() {
    let mut frames = Vec::new();
    v24_frame(&mut frames, b"TIT2", 0, b"\x03Kept");
    let start = frames.len();
    v24_frame(&mut frames, b"APIC", 0, b"image");
    v24_frame(&mut frames, b"TALB", 0, b"\x03Hidden");
    for bytes in [synchsafe_word(500), [0x80, 0, 0, 5], synchsafe_word(0)] {
        frames[start + 4..start + 8].copy_from_slice(&bytes);
        let scan = scan_id3(&v24_tag(&frames, 0));
        let tags = scan.tags().unwrap();
        assert_eq!(tags.title, "Kept");
        assert_eq!(tags.album, "");
    }
    let mut scan = opendac_board::mp3::IndexScan::EMPTY;
    let mut prefix = v24_tag(&frames, 0);
    let large = 2 * 1024 * 1024;
    prefix[6..10].copy_from_slice(&synchsafe_word(large + 512));
    scan.read_sector(&prefix, prefix.len() as u32);
    assert!(scan.tags().is_none());
    scan.reset();
    prefix[start + 14..start + 18].copy_from_slice(&synchsafe_word(large));
    prefix.resize(512, 0);
    scan.read_sector(&prefix, (large + 526) as u32);
    assert_eq!(scan.next_sector(), None);
    assert_eq!(scan.tags().unwrap().title, "Kept");

    frames.truncate(start);
    for _ in 0..63 {
        v24_frame(&mut frames, b"APIC", 0, b"image");
    }
    v24_frame(&mut frames, b"TALB", 0, b"\x03Too late");
    let scan = scan_id3(&v24_tag(&frames, 0));
    assert_eq!(scan.tags().unwrap().album, "");
}

#[test]
fn short_window_boundaries_match_legacy_reciprocals() {
    // Cover every even width in the nine short-band layouts, including
    // offsets before the first short window during mixed-block transitions.
    for width in (2..=66_i64).step_by(2) {
        let reciprocal = (i32::MAX as f32 / width as f32 - 1.0) as i64;
        for line in -108..=576_i64 {
            let legacy = (((((line << 16) * reciprocal) >> 32) + 1) >> 15).clamp(0, 2);
            let span = 3 * width;
            let window = i64::from(3 * line >= span) + i64::from(3 * line >= 2 * span);
            assert_eq!(window, legacy, "width {width}, line {line}");
        }
    }
}
