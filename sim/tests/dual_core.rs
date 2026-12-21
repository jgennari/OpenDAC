//! Linked `audio-engine-output-irq` playback through the dual-core Nano model.
//! These tests are pure Rust. They require a release ELF built with the
//! `audio-engine-output-irq` feature (set `NANO_RX` or use the local target).
use echolab::device_protocol::{Command, PAGE_COUNT, Reply};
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

fn reference(name: &str) -> Vec<u8> {
    read_fixture(&format!("sim/src/nano/testdata/{name}"))
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .into()
}

fn player_elf() -> Vec<u8> {
    let path = std::env::var_os("NANO_RX")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            root().join("target/live-player-verify/thumbv7m-none-eabi/release/menu")
        });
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
        let wire = run_instructions(&mut nano, 1_000_000);
        assert!(
            wire.len() <= 4096,
            "boot emitted {} wire words in one slice",
            wire.len()
        );
    }
    nano.device_enumerate().unwrap();
    assert_eq!(nano.device_ntc1(1, None).unwrap(), (2, 0));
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
    for (index, (actual, expected)) in wire[begin..end].iter().zip(expected).enumerate() {
        assert_eq!(actual, expected, "{context}: wire slot {index}");
    }
    assert!(
        wire[end..].iter().all(|&word| word == 0),
        "{context}: non-silent words after source credit"
    );
}

fn verify_eof(nano: &mut Nano, row: [u8; 512], rate: u32, frames: usize, name: &str) {
    assert_eq!(
        *nano.frame(),
        row,
        "{name}: EOF did not restore library row"
    );
    let status = nano.device_ntv1(2).unwrap();
    assert_eq!(
        &status[..5],
        &[4, rate, frames as u32, frames as u32, 0],
        "{name}: terminal NTV1 {status:?}"
    );
    assert_eq!(status[6], 0, "{name}: source underflow");
    assert_eq!(status[9], 0, "{name}: shutdown fault");
    assert_eq!(status[7] != 0, rate >= 88_200, "{name}: IRQ telemetry");
}

/// Decode the pinned FFmpeg output as native PCM, then apply the documented
/// linear interpolation for rates the Nano plays at 48 kHz.
fn mp3_reference(name: &str, channels: usize, source_rate: usize) -> Vec<i16> {
    let bytes = reference(&format!("{name}.s16le"));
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

fn verify_mp3_wire<'a>(wire: &'a [u32], expected: &[i16], name: &str) -> &'a [u32] {
    let begin = wire.iter().position(|&word| word != 0).expect(name) & !1;
    let end = begin + expected.len();
    assert!(wire.len() >= end + 960, "{name}: short MP3 silent tail");
    assert!(wire[..begin].iter().all(|&word| word == 0));
    assert!(wire[end..].iter().all(|&word| word == 0));
    assert_ne!(&expected[..2], &[0, 0], "{name}: ambiguous MP3 start");

    // Match the linked VBR check's 3-LSB bound at every native slot.
    // The separate board decoder tests apply their 1-LSB RMS limit to the
    // sustained CRC fixtures after conversion to 48 kHz.
    for (index, (&word, &expected)) in wire[begin..end].iter().zip(expected).enumerate() {
        assert_eq!(word & 0xffff, 0, "{name}: PCM16 wire slot {index}");
        let actual = (word as i32) >> 16;
        let error = actual - i32::from(expected);
        assert!(
            error.abs() <= 3,
            "{name}: slot {index}, {actual} vs {expected}"
        );
    }
    &wire[begin..end]
}

fn flac_reference(name: &str) -> Vec<u32> {
    let bytes = reference(&format!("{name}.s32le"));
    assert!(bytes.len().is_multiple_of(8));
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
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
    verify_eof(
        &mut nano,
        track_frame,
        48_000,
        PULSE_WORDS / 2,
        "48 kHz FLAC16",
    );
    let expected = flac_reference("pulse");
    assert_eq!(expected.len(), PULSE_WORDS);
    verify_exact_wire(&wire, &expected, "pulse");
    let begin = source_begin(&wire, &expected);
    let end = begin + PULSE_WORDS;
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
    verify_eof(
        &mut nano,
        track_frame,
        44_100,
        FLAC24_44K1_WORDS / 2,
        "44.1 kHz FLAC24",
    );
    let expected = flac_reference("stereo-44k1-24");
    assert_eq!(expected.len(), FLAC24_44K1_WORDS);
    verify_exact_wire(&wire, &expected, "stereo-44k1-24");
    let begin = source_begin(&wire, &expected);
    let end = begin + FLAC24_44K1_WORDS;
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
    let expected = mp3_reference("mp3-pulse", 2, 44_100);
    assert_eq!(expected.len(), MP3_FRAMES * 2);
    verify_eof(&mut nano, track_frame, 44_100, MP3_FRAMES, "MP3 VBR");
    verify_mp3_wire(&wire, &expected, "MP3 VBR");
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
    verify_eof(
        &mut nano,
        track_frame,
        48_000,
        expected.len() / 2,
        "48 kHz WAV PCM16",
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
        verify_eof(&mut nano, track_frame, rate, HIGH_FRAMES, name);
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
    let back_start = nano.cycles();
    nano.input(Event::Back);
    // The wheel hold becomes Back at 550 ms. Allow the 575 ms simulated
    // gesture to release and the codec's timed shutdown to finish.
    while nano.cycles() - back_start < 48_000_000 * 2 {
        back_wire.extend(run_instructions(&mut nano, 1_000_000));
    }
    let status = nano.device_ntv1(100).unwrap();
    back_wire.extend(nano.drain_wire());
    assert_eq!(status[0], 4, "Back failed to retire: {status:?}");
    assert_eq!(status[1], 96_000);
    assert!(
        status[2] > 0 && status[2] < HIGH_FRAMES as u32,
        "Back must stop before EOF: {status:?}"
    );
    assert_eq!(status[3], HIGH_FRAMES as u32);
    assert_eq!(
        (status[4], status[6], status[9]),
        (0, 0, 0),
        "Back fault: {status:?}"
    );
    assert_ne!(status[7], 0, "missing linked IRQ timing");
    assert!(back_wire.iter().any(|&word| word != 0));
    assert!(
        back_wire
            .iter()
            .rev()
            .take_while(|&&word| word == 0)
            .count()
            >= 960
    );

    assert_eq!(
        *nano.frame(),
        track_frame,
        "Back did not restore library row"
    );
    // Confirm the same complete revision via the guest USB control interface.
    let mut mirror = Vec::new();
    let mut frame_revision = None;
    for index in 0..PAGE_COUNT {
        let reply = nano
            .device_command(101 + u16::from(index), Command::Page(index))
            .unwrap();
        let Reply::Page {
            revision,
            index: page,
            bytes,
        } = reply
        else {
            panic!("missing USB control framebuffer page {index}: {reply:?}");
        };
        assert_eq!(page, index);
        assert_eq!(revision, *frame_revision.get_or_insert(revision));
        mirror.extend(bytes);
    }
    assert_eq!(mirror, track_frame, "Back did not restore library row");
    assert!(
        nano.drain_wire().iter().all(|&word| word == 0),
        "wire active after Back"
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
// gain. Keep the exact TX checksums alongside the full independent PCM comparison.
#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_direct_mp3_crc_fixtures_match_trimmed_reference() {
    let elf = player_elf();
    for (name, checksum) in [("mp3-crc-128", 0x3043_116f), ("mp3-crc-192", 0x97ca_0e38)] {
        let data = read_fixture(&format!("board/tests/fixtures/{name}.mp3"));
        let mut nano = boot_and_select_track(&elf, "PULSE.mp3", data);
        let track_frame = *nano.frame();
        nano.input(Event::Play);
        let wire = play_collect(&mut nano, 500);
        let expected = mp3_reference(name, 2, 44_100);
        assert_eq!(expected.len(), 132_300 * 2);
        verify_eof(&mut nano, track_frame, 44_100, 132_300, name);
        let samples = verify_mp3_wire(&wire, &expected, name);
        assert_eq!(
            fnv32_wire(samples),
            checksum,
            "{name}: trimmed MP3 TX checksum"
        );
    }
}

fn verify_linked_mp3_rate(rate: usize, channels: usize) {
    let elf = player_elf();
    let name = format!("mp3-{rate}");
    let expected = mp3_reference(&name, channels, rate);
    let mut nano = boot_and_select_track(&elf, "PULSE.mp3", reference(&format!("{name}.mp3")));
    let track_frame = *nano.frame();
    nano.input(Event::Play);
    let wire = play_collect(&mut nano, 160);
    verify_eof(&mut nano, track_frame, 48_000, expected.len() / 2, &name);
    let samples = verify_mp3_wire(&wire, &expected, &name);
    if channels == 1 {
        assert!(
            samples.chunks_exact(2).all(|pair| pair[0] == pair[1]),
            "{name}: mono duplication"
        );
    }
}

macro_rules! linked_mp3_rates {
    ($($name:ident: $rate:literal, $channels:literal;)*) => {
        $(
            #[test]
            #[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
            fn $name() {
                verify_linked_mp3_rate($rate, $channels);
            }
        )*
    };
}

linked_mp3_rates! {
    linked_mp3_rate_48000: 48_000, 2;
    linked_mp3_rate_8000: 8_000, 1;
    linked_mp3_rate_11025: 11_025, 1;
    linked_mp3_rate_12000: 12_000, 1;
    linked_mp3_rate_16000: 16_000, 1;
    linked_mp3_rate_22050: 22_050, 1;
    linked_mp3_rate_24000: 24_000, 1;
    linked_mp3_rate_32000: 32_000, 1;
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_flac_remaining_rate_and_precision_pairs_match_reference() {
    let elf = player_elf();
    let frames = 4097;
    for (rate, bits) in [(44_100, 16), (48_000, 24), (88_200, 16), (96_000, 16)] {
        let name = format!("flac-{rate}-{bits}.flac");
        let expected: Vec<_> = (0..frames as i32)
            .flat_map(|i| {
                [
                    (i * 197 + 761) % 8009 - 4004,
                    (i * 421 + 1201) % 5011 - 2505,
                ]
                .map(|sample| (sample << (32 - bits)) as u32)
            })
            .collect();
        let mut nano = boot_and_select_track(&elf, "PULSE.flac", reference(&name));
        let track_frame = *nano.frame();
        nano.input(Event::Play);
        let wire = play_collect(&mut nano, 150);
        verify_eof(&mut nano, track_frame, rate, frames, &name);
        verify_exact_wire(&wire, &expected, &name);
    }
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_irq_full_volume_restart_matches_ffmpeg() {
    // FFmpeg decoded the 96 kHz PCM24 FLAC to stereo s32le, preserving the
    // 24 source bits in the high bits of each 32-bit wire slot.
    let expected = flac_reference("restart-96000-24");
    assert_eq!(expected.len(), 98_305 * 2);
    let mut nano = Nano::load(&player_elf()).unwrap();
    // Reproduce the witness without OLED refresh traffic.
    nano.set_oled_acknowledge(false);
    nano.mount(vec![(
        "PULSE.flac".into(),
        reference("restart-96000-24.flac"),
    )])
    .unwrap();

    let run = |nano: &mut Nano, instructions| {
        let wire = run_instructions(nano, instructions);
        nano.drain_host();
        wire
    };
    for _ in 0..16 {
        run(&mut nano, 1_000_000);
    }
    nano.device_enumerate().unwrap();
    let mut seq = 1;
    assert_eq!(nano.device_ntc1(seq, None).unwrap(), (2, 0));
    let send = |nano: &mut Nano, seq: &mut u16, event| {
        *seq += 1;
        assert_eq!(
            nano.device_command(*seq, Command::Input(event)).unwrap(),
            Reply::Ack
        );
    };
    let status = |nano: &mut Nano, seq: &mut u16| {
        *seq += 1;
        nano.device_ntv1(*seq).unwrap()
    };
    for _ in 0..3 {
        send(&mut nano, &mut seq, Event::Select);
        run(&mut nano, 600_000);
    }

    let mut first = Vec::new();
    send(&mut nano, &mut seq, Event::Play);
    let mut stop_requested = false;
    let mut stopped = false;
    for _ in 0..200 {
        first.extend(run(&mut nano, 220_000));
        let report = status(&mut nano, &mut seq);
        assert_eq!(report[4], 0, "first pass: {report:?}");
        if !stop_requested && report[0] == 2 && report[2] >= 5760 {
            send(&mut nano, &mut seq, Event::Back);
            stop_requested = true;
        }
        if stop_requested && report[0] == 4 {
            let begin = source_begin(&first, &expected);
            let words = report[2] as usize * 2;
            assert!(
                words >= 5760 * 2 && words < expected.len(),
                "Back must interrupt playback: {report:?}"
            );
            for (index, (actual, expected)) in first[begin..begin + words]
                .iter()
                .zip(&expected)
                .enumerate()
            {
                assert_eq!(actual, expected, "pre-Back wire slot {index}");
            }
            stopped = true;
            break;
        }
    }
    assert!(stopped, "Back did not retire the first session");

    nano.clear_codec_events();
    let has_gain = |nano: &Nano, code| {
        nano.codec_events()
            .iter()
            .any(|event| event.register == 0x090002 && event.value == code)
    };
    let mut restart = Vec::new();
    send(&mut nano, &mut seq, Event::Play);
    let mut full_gain_requested = false;
    let mut restart_running = false;
    for _ in 0..240 {
        restart.extend(run(&mut nano, 220_000));
        let report = status(&mut nano, &mut seq);
        assert_eq!(report[4], 0, "restart guest NTV1 {report:?}");
        restart_running |= report[0] == 2;
        if !full_gain_requested && report[0] == 2 && has_gain(&nano, 124) {
            send(&mut nano, &mut seq, Event::Rotate(100));
            full_gain_requested = true;
        }
        if restart_running && report[0] == 4 {
            assert!(
                full_gain_requested && has_gain(&nano, 0),
                "restart did not reach full codec volume"
            );
            assert_eq!(&report[1..4], &[96_000, 98_305, 98_305]);
            assert_eq!(report[6], 0, "restart source underflow");
            verify_exact_wire(&restart, &expected, "full-volume restart");
            return;
        }
    }
    panic!("timed out waiting for restart EOF");
}
