//! Linked `audio-engine-output-irq` playback through the dual-core Nano model.
//! These tests are pure Rust. They require a release ELF built with the
//! `audio-engine-output-irq` feature (set `NANO_RX` or use the local target).
use echolab::ui::Event;
use echolab_sim::nano::Nano;
use std::path::{Path, PathBuf};

const HIGH_FRAMES: usize = 100_000;
const PULSE_WORDS: usize = 24_578;
const PULSE_FNV: u64 = 0x497e_824c_7410_a47c;
const FLAC24_44K1_WORDS: usize = 814;
const FLAC24_44K1_FNV: u64 = 0x24d3_b578_6b64_1710;
const MP3_FRAMES: usize = 27_342;

const HIGH96_FLAC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/nano/testdata/high96.flac"
));
const HIGH88_FLAC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/nano/testdata/high88.flac"
));

// Sparse PCM checks from an independent FFmpeg decode of mp3-pulse.mp3.
const MP3_CHECK: &[(usize, usize, i16)] = &[
    (0, 0, 130),
    (0, 1, 13),
    (1, 0, 1001),
    (1, 1, 706),
    (100, 0, -229),
    (100, 1, 180),
    (500, 0, -1316),
    (500, 1, 930),
    (1200, 0, -2599),
    (1200, 1, -2110),
    (2400, 0, -5361),
    (2400, 1, -4056),
    (4000, 0, -8347),
    (4000, 1, -6189),
    (6000, 0, -10714),
    (6000, 1, -7836),
    (8000, 0, -11392),
    (8000, 1, -8084),
    (10000, 0, -10641),
    (10000, 1, -6893),
    (12000, 0, -8820),
    (12000, 1, -4468),
    (14000, 0, -6484),
    (14000, 1, -1224),
    (16000, 0, -4279),
    (16000, 1, 2233),
    (18000, 0, -2455),
    (18000, 1, 5250),
    (20000, 0, -982),
    (20000, 1, 7396),
    (22000, 0, -15),
    (22000, 1, 8204),
    (24000, 0, 1023),
    (24000, 1, 7511),
    (26000, 0, 2254),
    (26000, 1, 5448),
    (27000, 0, 3151),
    (27000, 1, 4035),
    (27340, 0, -11782),
    (27340, 1, 7781),
    (27341, 0, -10053),
    (27341, 1, 6794),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .into()
}

fn player_elf() -> Vec<u8> {
    let path = std::env::var_os("NANO_RX")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target/m2-hw/thumbv7m-none-eabi/release/menu"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn read_fixture(path: &str) -> Vec<u8> {
    std::fs::read(root().join(path)).unwrap_or_else(|error| panic!("read {path}: {error}"))
}

fn run_instructions(nano: &mut Nano, instructions: u32) -> Vec<u32> {
    nano.run(instructions).unwrap();
    nano.drain_wire()
}

fn boot_and_select_track(elf: &[u8], name: &str, data: Vec<u8>) -> Nano {
    let mut nano = Nano::load(elf).unwrap();
    nano.mount(vec![(name.into(), data)]).unwrap();
    for _ in 0..16 {
        assert!(run_instructions(&mut nano, 1_000_000).len() <= 4096);
    }
    for _ in 0..3 {
        nano.input(Event::Select);
        for _ in 0..5 {
            run_instructions(&mut nano, 1_000_000);
        }
    }
    nano.drain_wire();
    nano
}

/// Run foreground slices until TX stops and the wire stays idle.
fn play_collect(nano: &mut Nano, max_ticks: usize) -> Vec<u32> {
    let mut wire = Vec::new();
    let mut saw_signal = false;
    let mut idle = 0;
    for _ in 0..max_ticks {
        let chunk = run_instructions(nano, 1_000_000);
        if chunk.is_empty() {
            if saw_signal {
                idle += 1;
                if idle >= 10 {
                    break;
                }
            }
            continue;
        }
        idle = 0;
        if chunk.iter().any(|&word| word != 0) {
            saw_signal = true;
        }
        wire.extend(chunk);
    }
    assert!(saw_signal, "playback produced no signal");
    wire
}

fn fnv_wire(words: &[u32]) -> u64 {
    // The merged native renderer passes left-justified samples through the
    // 32-bit slot; the archived reference checksums cover the former >>2 form.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &word in words {
        assert_eq!(word & 3, 0, "unaligned left-justified sample {word:#010x}");
        let word = ((word as i32) >> 2) as u32;
        for byte in word.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn fnv32_wire(words: &[u32]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for &word in words {
        assert_eq!(word & 3, 0, "unaligned left-justified sample {word:#010x}");
        let word = ((word as i32) >> 2) as u32;
        for byte in word.to_le_bytes() {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
    }
    hash
}

fn source_begin(wire: &[u32], expected: &[u32]) -> usize {
    let expected_first = expected.iter().position(|&word| word != 0).unwrap_or(0) & !1;
    let wire_first = wire
        .iter()
        .position(|&word| word != 0)
        .expect("missing wire signal")
        & !1;
    assert!(
        wire_first >= expected_first,
        "wire signal precedes expected stereo start"
    );
    wire_first - expected_first
}

fn verify_exact_wire(wire: &[u32], expected: &[u32], context: &str) {
    let begin = source_begin(wire, expected);
    let end = begin + expected.len();
    assert!(
        wire.len() >= end + 960,
        "{context}: missing silent tail: {} words",
        wire.len().saturating_sub(end)
    );
    assert!(
        wire[..begin].iter().all(|&word| word == 0),
        "{context}: startup wire was not silent"
    );
    assert_eq!(
        &wire[begin..end],
        expected,
        "{context}: source PCM differs from the independent reference"
    );
    assert!(
        wire[end..].iter().all(|&word| word == 0),
        "{context}: non-silent words after source credit"
    );
}

fn high_expected() -> Vec<u32> {
    let mut expected = Vec::with_capacity(HIGH_FRAMES * 2);
    for index in 0..HIGH_FRAMES {
        let (left, right) = if index % 8192 < 480 {
            (1000i64, -1000i64)
        } else {
            (0, 0)
        };
        expected.push(((left as i32) << 8) as u32);
        expected.push(((right as i32) << 8) as u32);
    }
    expected
}

fn wav_fixture(frames: usize) -> (Vec<u8>, Vec<u32>) {
    let data_size = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes()); // PCM
    wav.extend(2_u16.to_le_bytes()); // stereo
    wav.extend(48_000_u32.to_le_bytes());
    wav.extend(192_000_u32.to_le_bytes());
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

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_direct_flac_pulse_48k_matches_reference() {
    let elf = player_elf();
    let mut nano = boot_and_select_track(
        &elf,
        "PULSE.flac",
        read_fixture("board/tests/fixtures/pulse.flac"),
    );
    let track_frame = *nano.frame();
    nano.input(Event::Play);
    let wire = play_collect(&mut nano, 120);
    assert_eq!(
        *nano.frame(),
        track_frame,
        "EOF did not restore library row"
    );
    let begin = wire
        .iter()
        .position(|&word| word != 0)
        .expect("missing signal")
        & !1;
    let end = begin + PULSE_WORDS;
    assert!(wire.len() >= end + 960);
    assert!(wire[..begin].iter().all(|&word| word == 0));
    assert!(wire[end..].iter().all(|&word| word == 0));
    assert_eq!(fnv_wire(&wire[begin..end]), PULSE_FNV, "48 kHz FLAC16 PCM");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_direct_flac24_44k1_matches_reference() {
    let elf = player_elf();
    let mut nano = boot_and_select_track(
        &elf,
        "PULSE.flac",
        read_fixture("board/tests/fixtures/stereo-44k1-24.flac"),
    );
    let track_frame = *nano.frame();
    nano.input(Event::Play);
    let wire = play_collect(&mut nano, 120);
    assert_eq!(
        *nano.frame(),
        track_frame,
        "EOF did not restore library row"
    );
    let begin = wire
        .iter()
        .position(|&word| word != 0)
        .expect("missing signal")
        & !1;
    let end = begin + FLAC24_44K1_WORDS;
    assert!(wire.len() >= end + 960);
    assert!(wire[end..].iter().all(|&word| word == 0));
    assert_eq!(
        fnv_wire(&wire[begin..end]),
        FLAC24_44K1_FNV,
        "44.1 kHz FLAC24 PCM"
    );
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_direct_mp3_44k1_matches_reference() {
    let elf = player_elf();
    let mut nano = boot_and_select_track(
        &elf,
        "PULSE.mp3",
        read_fixture("board/tests/fixtures/mp3-pulse.mp3"),
    );
    let track_frame = *nano.frame();
    nano.input(Event::Play);
    let wire = play_collect(&mut nano, 120);
    assert_eq!(
        *nano.frame(),
        track_frame,
        "EOF did not restore library row"
    );
    let begin = wire
        .iter()
        .position(|&word| word != 0)
        .expect("missing signal")
        & !1;
    let end = begin + MP3_FRAMES * 2;
    assert!(wire.len() >= end + 960, "short MP3 silent tail");
    assert!(wire[..begin].iter().all(|&word| word == 0));
    assert!(wire[end..].iter().all(|&word| word == 0));
    for &(frame, channel, expected) in MP3_CHECK {
        let word = wire[begin + frame * 2 + channel];
        let actual = ((word as i32) >> 16) as i16;
        assert!(
            (i32::from(actual) - i32::from(expected)).abs() <= 3,
            "MP3 frame {frame} channel {channel}: {actual} vs {expected}"
        );
    }
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_wav_48k_matches_synthesized_pcm() {
    let elf = player_elf();
    let (wav, expected) = wav_fixture(9_617);
    let mut nano = boot_and_select_track(&elf, "TEST.wav", wav);
    let track_frame = *nano.frame();
    nano.input(Event::Play);
    let wire = play_collect(&mut nano, 160);
    assert_eq!(
        *nano.frame(),
        track_frame,
        "EOF did not restore library row"
    );
    verify_exact_wire(&wire, &expected, "48 kHz WAV PCM16");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_irq_high_rate_flac_96k_and_88k2_match_reference() {
    let elf = player_elf();
    let expected = high_expected();
    for (name, file, rate) in [
        ("96 kHz", HIGH96_FLAC, 96_000),
        ("88.2 kHz", HIGH88_FLAC, 88_200),
    ] {
        let mut nano = boot_and_select_track(&elf, "PULSE.flac", file.to_vec());
        let track_frame = *nano.frame();
        nano.input(Event::Play);
        let wire = play_collect(&mut nano, 220);
        assert_eq!(
            *nano.frame(),
            track_frame,
            "{name}: EOF did not restore library row"
        );
        verify_exact_wire(&wire, &expected, name);
        assert!(
            wire.len() >= 200_000,
            "{rate} Hz did not stream a full tail"
        );
    }
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_irq_pause_back_and_same_boot_restart() {
    let elf = player_elf();
    let expected = high_expected();
    let mut nano = boot_and_select_track(&elf, "PULSE.flac", HIGH96_FLAC.to_vec());
    let track_frame = *nano.frame();
    nano.input(Event::Play);

    // Wait for source PCM, then pause with Play and confirm TX holds silence.
    let mut wire = Vec::new();
    let mut started = false;
    for _ in 0..120 {
        let chunk = run_instructions(&mut nano, 100_000);
        if chunk.iter().any(|&word| word != 0) {
            started = true;
        }
        wire.extend(chunk);
        if started && wire.iter().filter(|&&word| word != 0).count() > 200 {
            break;
        }
    }
    assert!(started, "high-rate playback never started");
    nano.input(Event::Play); // Pause.
    for _ in 0..8 {
        let chunk = run_instructions(&mut nano, 100_000);
        wire.extend(chunk);
    }
    let paused_len = wire.len();
    for _ in 0..20 {
        let chunk = run_instructions(&mut nano, 100_000);
        wire.extend(chunk);
    }
    // While paused the transport can emit only silence.
    assert!(
        wire[paused_len..].iter().all(|&word| word == 0),
        "paused playback emitted signal"
    );

    // Resume and finish through EOF, then verify the complete source stream.
    nano.input(Event::Play);
    let resumed = play_collect(&mut nano, 120);
    // Pause may insert silence in the zero region; source order is unchanged.
    let mut all = wire;
    all.extend(resumed);
    let nonzero: Vec<_> = all.iter().copied().filter(|&word| word != 0).collect();
    let mut expected_nonzero = expected.iter().copied().filter(|&word| word != 0);
    assert_eq!(nonzero, expected_nonzero.by_ref().collect::<Vec<_>>());
    assert!(all.iter().rev().take_while(|&&word| word == 0).count() >= 960);
    assert_eq!(
        *nano.frame(),
        track_frame,
        "EOF did not return to library row"
    );

    // Back stops an in-progress play and returns to the browser.
    nano.input(Event::Play);
    let mut back_wire = Vec::new();
    let mut started = false;
    for _ in 0..120 {
        let chunk = run_instructions(&mut nano, 100_000);
        if chunk.iter().any(|&word| word != 0) {
            started = true;
        }
        back_wire.extend(chunk);
        if started {
            break;
        }
    }
    assert!(started);
    nano.input(Event::Back);
    for _ in 0..60 {
        let chunk = run_instructions(&mut nano, 1_000_000);
        back_wire.extend(chunk);
    }
    assert!(back_wire.iter().any(|&word| word != 0));
    assert_eq!(
        *nano.frame(),
        track_frame,
        "Back did not restore library row"
    );
    // Same-boot restart: the selected track is still current after Back.
    nano.input(Event::Play);
    let restart_wire = play_collect(&mut nano, 220);
    verify_exact_wire(&restart_wire, &expected, "same-boot restart");
}
// The legacy host decoder goldens for the untrimmed 144000-frame fixtures
// (TX checksums 0x56028559 and 0x90406d5f) remain covered by
// board/tests/mp3_decode.rs. The linked IRQ player trims the LAME
// delay/padding to 132300 frames and runs the digital-only default at unity
// gain, so its exact TX slices have these independent FNV-1a checksums.
#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_direct_mp3_crc_fixtures_match_trimmed_reference() {
    let elf = player_elf();
    for (name, path, checksum) in [
        (
            "mp3-crc-128.mp3",
            "board/tests/fixtures/mp3-crc-128.mp3",
            0x3043_116fu32,
        ),
        (
            "mp3-crc-192.mp3",
            "board/tests/fixtures/mp3-crc-192.mp3",
            0x97ca_0e38u32,
        ),
    ] {
        let mut nano = boot_and_select_track(&elf, "PULSE.mp3", read_fixture(path));
        let track_frame = *nano.frame();
        nano.input(Event::Play);
        let wire = play_collect(&mut nano, 500);
        assert_eq!(
            *nano.frame(),
            track_frame,
            "{name}: EOF did not restore library row"
        );
        let begin = wire
            .iter()
            .position(|&word| word != 0)
            .unwrap_or_else(|| panic!("{name}: missing MP3 signal"))
            & !1;
        let end = begin + 132_300 * 2;
        assert!(wire.len() >= end + 960, "{name}: short MP3 silent tail");
        assert!(
            wire[..begin].iter().all(|&word| word == 0),
            "{name}: startup wire was not silent"
        );
        assert!(
            wire[end..].iter().all(|&word| word == 0),
            "{name}: non-silent words after MP3 EOF"
        );
        assert_eq!(
            fnv32_wire(&wire[begin..end]),
            checksum,
            "{name}: trimmed MP3 TX checksum"
        );
    }
}
