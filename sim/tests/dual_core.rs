//! Linked `audio-engine-output-irq` playback through the dual-core Nano model.
//! These tests are pure Rust. They require a release ELF built with the
//! `audio-engine-output-irq` feature (set `NANO_RX` or use the local target).
use opendac::device_protocol::{Command, PAGE_COUNT, Reply};
use opendac::ui::Event;
use opendac_sim::nano::Nano;
use std::path::{Path, PathBuf};

#[path = "common/replay.rs"]
mod replay;

const HIGH_FRAMES: usize = 100_000;
const PULSE_WORDS: usize = 24_578;
const PULSE_FNV: u64 = 0x497e_824c_7410_a47c;
const FLAC24_44K1_WORDS: usize = 814;
const FLAC24_44K1_FNV: u64 = 0x24d3_b578_6b64_1710;
const MP3_FRAMES: usize = 27_342;
const SYNTHETIC_FLAC_FRAMES: usize = 4097;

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
    let path = opendac_xtask::player::test_image();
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
    select_track(Nano::load(elf).unwrap(), name, data)
}

fn select_track(nano: Nano, name: &str, data: Vec<u8>) -> Nano {
    select_first_track(nano, vec![(name.into(), data)], 5)
}

fn select_first_track(mut nano: Nano, media: Vec<(String, Vec<u8>)>, settle_slices: usize) -> Nano {
    nano.mount(media).unwrap();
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
    for _ in 0..2 {
        nano.input(Event::Select);
        for _ in 0..settle_slices {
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
    compare_mp3_slots(&wire[begin..end], expected, name);
    &wire[begin..end]
}

fn compare_mp3_slots(wire: &[u32], expected: &[i16], name: &str) {
    assert_eq!(wire.len(), expected.len(), "{name}: MP3 slot count");
    // Match the linked VBR check's 3-LSB bound at every native slot.
    // The separate board decoder tests apply their 1-LSB RMS limit to the
    // sustained CRC fixtures after conversion to 48 kHz.
    for (index, (&word, &expected)) in wire.iter().zip(expected).enumerate() {
        assert_eq!(word & 0xffff, 0, "{name}: PCM16 wire slot {index}");
        let actual = (word as i32) >> 16;
        let error = actual - i32::from(expected);
        assert!(
            error.abs() <= 3,
            "{name}: slot {index}, {actual} vs {expected}"
        );
    }
}

fn flac_reference(name: &str) -> Vec<u32> {
    let bytes = reference(&format!("{name}.s32le"));
    assert!(bytes.len().is_multiple_of(8));
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}

fn synthetic_flac_slots(bits: u32) -> Vec<u32> {
    // The stereo source documented in testdata/reference-pcm.md.
    (0..SYNTHETIC_FLAC_FRAMES as i32)
        .flat_map(|i| {
            [
                (i * 197 + 761) % 8009 - 4004,
                (i * 421 + 1201) % 5011 - 2505,
            ]
            .map(|sample| (sample << (32 - bits)) as u32)
        })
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

fn wav_fixture(frames: usize, rate: u32) -> (Vec<u8>, Vec<u32>) {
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

fn verify_silent_fault(mut nano: Nano, fault: u32, detail: Option<u32>, context: &str) {
    nano.input(Event::Play);
    for _ in 0..30 {
        let wire = run_instructions(&mut nano, 1_000_000);
        assert!(
            wire.iter().all(|&word| word == 0),
            "{context}: audio escaped"
        );
    }

    let status = nano.device_ntv1(2).unwrap();
    assert_eq!(status[4], fault, "{context}: NTV1 {status:?}");
    if let Some(detail) = detail {
        assert_eq!(status[13], detail, "{context}: fault detail");
    }
    assert_eq!(status[2], 0, "{context}: source frames credited on failure");
    assert_eq!(status[9], 0, "{context}: shutdown fault");
    let probe = nano.playback_probe();
    assert!(probe.cal_idle && probe.sd_idle, "{context}: {probe:?}");
    assert!(!probe.tx && probe.dma_channels == 0, "{context}: {probe:?}");
    assert!(!nano.codec_unmuted(), "{context}: codec unmuted");
}

fn read_player_profile(nano: &mut Nano, seq: u16) -> [u32; 4] {
    let mut request = [0; 64];
    request[..2].copy_from_slice(&[1, 0x21]);
    request[2..4].copy_from_slice(&seq.to_le_bytes());
    let reply = nano.device_exchange(&request).unwrap();
    assert_eq!(&reply[..4], &[1, 0xa1, request[2], request[3]]);
    assert_eq!(&reply[4..8], b"PRF1");
    assert_eq!(&reply[24..], &[0; 40]);
    std::array::from_fn(|i| u32::from_le_bytes(reply[8 + i * 4..12 + i * 4].try_into().unwrap()))
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_player_profile_reports_live_and_retired_metrics() {
    let elf = player_elf();
    let mut nano = boot_and_select_track(&elf, "HIGH.flac", HIGH96_FLAC.to_vec());
    assert_eq!(read_player_profile(&mut nano, 2), [u32::MAX; 4]);

    let mut bad = [0; 64];
    bad[..5].copy_from_slice(&[1, 0x21, 3, 0, 1]);
    assert_eq!(nano.device_exchange(&bad).unwrap()[1], 0xff);

    let row = *nano.frame();
    nano.input(Event::Play);
    let mut live = None;
    for seq in (4..64).step_by(2) {
        run_instructions(&mut nano, 1_000_000);
        let status = nano.device_ntv1(seq).unwrap();
        if status[0] == 2 && status[2] > 0 {
            let mut settings_request = [0; 64];
            settings_request[..4].copy_from_slice(&[1, 0x22, 0x34, 0x12]);
            let settings_reply = nano.device_exchange(&settings_request).unwrap();
            assert_eq!(&settings_reply[..8], b"\x01\xa2\x34\x12CFG1");
            assert_eq!(&settings_reply[8..], &[0; 56]);
            live = Some(read_player_profile(&mut nano, seq + 1));
            break;
        }
    }
    let live = live.expect("never sampled active playback");
    assert!((1..87_382).contains(&live[0]), "{live:?}");
    assert!((1..349_526).contains(&live[1]), "{live:?}");
    assert!(live[2] < 100_000, "{live:?}");
    assert_eq!(live[3], 0, "{live:?}");

    play_collect(&mut nano, 120);
    verify_eof(&mut nano, row, 96_000, HIGH_FRAMES, "PRF1 test");
    let retired = read_player_profile(&mut nano, 65);
    assert!(
        retired[0] >= live[0] && retired[1] >= live[1],
        "{live:?} -> {retired:?}"
    );
    assert!(retired[2] <= live[2], "{live:?} -> {retired:?}");
    assert_eq!(retired[3], 0, "{retired:?}");
    assert_eq!(read_player_profile(&mut nano, 66), retired);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_player_profile_counts_a_pcm_deadline_miss() {
    let elf = player_elf();
    let mut nano = boot_and_select_track(&elf, "HIGH.flac", HIGH96_FLAC.to_vec());
    let row = *nano.frame();
    let idle = nano.playback_probe();
    nano.clear_codec_events();
    nano.set_host_muted(false);
    nano.input(Event::Play);
    let mut live = None;
    let mut saw_pcm = false;
    for seq in 2..64 {
        saw_pcm |= run_instructions(&mut nano, 100_000)
            .iter()
            .any(|&word| word != 0);
        let status = nano.device_ntv1(seq).unwrap();
        if saw_pcm && status[0] == 2 && (1..status[3]).contains(&status[2]) {
            live = Some(status);
            break;
        }
    }
    let live = live.expect("never reached active PCM");
    assert_eq!((live[1], live[4], live[6]), (96_000, 0, 0), "{live:?}");
    assert_eq!(read_player_profile(&mut nano, 64)[3], 0);

    assert!(
        nano.codec_unmuted(),
        "codec never unmuted before starvation"
    );
    nano.drain_wire();
    let wire_base = nano.wire_words();
    let hold_start = nano.cycles();

    // Keep wire and DMA time advancing while the foreground cannot refill PCM.
    nano.hold_playback_foreground(60_000);
    for _ in 0..2 {
        nano.run(1_000_000).unwrap();
    }
    let timing = nano.finish_rollover_replay();
    assert_eq!(timing.foreground_stalls, 1, "{timing:?}");
    assert!(timing.underrun, "modeled TX FIFO never ran dry: {timing:?}");

    let fault = nano.device_ntv1(65).unwrap();
    // NTV1 independently records output fault 24 and the IRQ's Starved detail.
    assert_eq!(
        (fault[4], fault[6], fault[12] & 0xff),
        (24, 1, 10),
        "{fault:?}"
    );
    assert!((1..fault[3]).contains(&fault[2]), "{fault:?}");
    assert_eq!(read_player_profile(&mut nano, 66)[3], 1);

    // Allow the codec's guarded silent shutdown to finish before asserting
    // that all owners and clocks have retired.
    let mut seq = 67;
    let terminal = loop {
        nano.run(1_000_000).unwrap();
        let status = nano.device_ntv1(seq).unwrap();
        seq += 1;
        if matches!(status[0], 4..=6) {
            break status;
        }
        assert!(
            seq < 127,
            "starvation cleanup did not terminate: {status:?}"
        );
    };
    assert_eq!(
        &terminal[..5],
        &[5, 96_000, fault[2], HIGH_FRAMES as u32, 24]
    );
    assert_eq!(
        (terminal[6], terminal[9], terminal[12]),
        (1, 0, 10),
        "{terminal:?}"
    );
    replay::assert_retired(&mut nano, idle.route);
    assert!(!nano.codec_unmuted(), "codec unmuted after failure");

    let wire = nano.drain_wire();
    assert_eq!(wire.len() as u64, nano.wire_words() - wire_base);
    let events = nano.codec_events();
    let mute = events
        .iter()
        .find(|event| (event.register, event.value) == (0x090003, 0xcf))
        .expect("missing emergency mute");
    assert!((hold_start..hold_start + 80_000 * 48).contains(&mute.cycles));
    let mute_slot = usize::try_from(mute.wire_words - wire_base).unwrap();
    eprintln!(
        "starvation: emergency mute {} modeled cycles after hold, \
         {} clocked slots after mute, NTV1 {terminal:?}",
        mute.cycles - hold_start,
        wire.len() - mute_slot,
    );
    assert!(!wire[mute_slot..].is_empty(), "missing clocked shutdown");
    assert!(
        wire[mute_slot..].iter().all(|&word| word == 0),
        "stale PCM after mute"
    );
    replay::assert_shutdown(events, &wire, wire_base, false);
    let host_frames = mute.host_frames;
    let captured_frames: usize = nano
        .drain_host()
        .iter()
        .map(|chunk| chunk.pcm.len() / 2)
        .sum();
    assert_ne!(host_frames, 0, "host audio was never admitted");
    assert_eq!(
        captured_frames as u64, host_frames,
        "audio escaped after fault mute"
    );

    let profile = read_player_profile(&mut nano, seq);
    assert_eq!(profile[3], 1, "{profile:?}");
    let retired = nano.playback_probe();
    // Back clears the failed transport and returns to the selected library row.
    assert_eq!(
        nano.device_command(seq + 1, Command::Input(Event::Back))
            .unwrap(),
        Reply::Ack
    );
    for _ in 0..10 {
        assert!(run_instructions(&mut nano, 1_000_000).is_empty());
    }
    assert!(
        *nano.frame() == row,
        "Back did not restore the selected row"
    );
    assert_eq!(nano.device_ntv1(seq + 2).unwrap(), terminal);
    assert_eq!(read_player_profile(&mut nano, seq + 3), profile);
    assert!(nano.drain_wire().is_empty() && nano.drain_host().is_empty());
    let stopped = nano.playback_probe();
    assert_eq!(stopped.dma_arms, retired.dma_arms);
    assert_eq!(stopped.dma_starts, retired.dma_starts);

    nano.input(Event::Play);
    let mut restart = Vec::new();
    let mut restart_live = None;
    seq += 4;
    for _ in 0..60 {
        restart.extend(run_instructions(&mut nano, 1_000_000));
        let status = nano.device_ntv1(seq).unwrap();
        seq += 1;
        if status[0] == 2 && status[2] > 0 {
            restart_live = Some(read_player_profile(&mut nano, seq));
            break;
        }
    }
    let restart_live = restart_live.expect("same-boot restart never reached live playback");
    assert_eq!(restart_live[3], 0, "{restart_live:?}");
    restart.extend(play_collect(&mut nano, 120));
    verify_exact_wire(&restart, &high_expected(), "restart after starvation");
    verify_eof(
        &mut nano,
        row,
        96_000,
        HIGH_FRAMES,
        "restart after starvation",
    );
    replay::assert_retired(&mut nano, idle.route);
    assert_eq!(nano.playback_probe().dma_starts, retired.dma_starts + 1);
    assert_eq!(read_player_profile(&mut nano, seq + 1)[3], 0);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_player_profile_excludes_a_dma_bus_fault() {
    let elf = player_elf();
    let mut nano = boot_and_select_track(&elf, "HIGH.flac", HIGH96_FLAC.to_vec());
    nano.input(Event::Play);
    let mut started = false;
    for seq in 2..64 {
        run_instructions(&mut nano, 1_000_000);
        let status = nano.device_ntv1(seq).unwrap();
        started |= status[0] == 2 && status[2] > 0;
        if started {
            break;
        }
    }
    assert!(started, "never reached active PCM");
    nano.inject_stuck_dma();
    for _ in 0..20 {
        run_instructions(&mut nano, 1_000_000);
    }
    let status = nano.device_ntv1(64).unwrap();
    assert_eq!((status[0], status[4]), (6, 24), "{status:?}");
    // The model reports Error::Dma, distinct from the deadline fault.
    assert_eq!(status[12] & 0xff, 4, "{status:?}");
    assert_eq!(read_player_profile(&mut nano, 65)[3], 0);
    assert_eq!(read_player_profile(&mut nano, 66)[3], 0);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_core_b_startup_fault_and_missing_ack_retire_silently() {
    use opendac_xtask::elf::{Elf, PT_LOAD};

    let image = player_elf();
    let elf = Elf::parse(&image).unwrap();
    let reset = elf.symbols_named("opendac_decode_core_reset")[0].value & !1;
    let file = read_fixture("board/tests/fixtures/pulse.flac");
    if elf.section_by_name(".cal_module").is_some() {
        // Firmware checks altered startup instructions before releasing CAL.
        let source = elf.symbols_named("__cal_rx_source")[0].value;
        let offset = (reset - source) as usize;
        for instruction in [0xde00_u16, 0xbf30] {
            let mut nano = Nano::load(&image).unwrap();
            cal_source_mut_after_reset(&mut nano)[offset..offset + 2]
                .copy_from_slice(&instruction.to_le_bytes());
            let nano = select_track(nano, "PULSE.flac", file.clone());
            verify_silent_fault(nano, 8, None, "CAL reset shim checksum");
        }
        return;
    }
    let segment = elf
        .segments
        .iter()
        .find(|segment| {
            segment.kind == PT_LOAD
                && (segment.vaddr..segment.vaddr + segment.filesz).contains(&reset)
        })
        .expect("Core B reset shim must be in Core A's image");
    let offset = (segment.offset + reset - segment.vaddr) as usize;
    for (instruction, detail, context) in [
        (0xde00_u16, 14, "CAL reset instruction fault"), // UDF
        (0xbf30, 15, "CAL reset without acknowledgement"), // WFI
    ] {
        // Core A copies this shim into the mirror, then starts the actual
        // worker launch path. Neither instruction can publish Running.
        let mut patched = image.clone();
        patched[offset..offset + 2].copy_from_slice(&instruction.to_le_bytes());
        let nano = boot_and_select_track(&patched, "PULSE.flac", file.clone());
        verify_silent_fault(nano, 8, Some(detail), context);
    }
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_core_b_bad_first_flac_frame_retires_silently() {
    let mut file = read_fixture("board/tests/fixtures/pulse.flac");
    // Preserve all metadata so Core A accepts the track and Core B reaches
    // frame decoding. Walk the FLAC metadata blocks to the first sync word.
    let mut at = 4;
    loop {
        let last = file[at] & 0x80 != 0;
        let len = u32::from_be_bytes([0, file[at + 1], file[at + 2], file[at + 3]]);
        at += 4 + len as usize;
        if last {
            break;
        }
    }
    assert_eq!(file[at], 0xff);
    file[at] = 0;
    let nano = boot_and_select_track(&player_elf(), "PULSE.flac", file);
    // NTV1 fault 16 + worker status 5 (DecodeFault).
    verify_silent_fault(nano, 21, None, "malformed first FLAC frame");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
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
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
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
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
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
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_gapless_auto_advance_at_48k() {
    for (mp3, channels, rate, settle) in [("mp3-48000", 2, 48000, 5), ("mp3-11025", 1, 11025, 12)] {
        check_album(mp3, channels, rate, settle);
    }
}

fn check_album(mp3_name: &str, channels: usize, rate: usize, settle: usize) {
    const RATE: u32 = 48_000;
    const SYSTEM_HZ: u64 = 48_000_000;
    const DMA_BLOCK: usize = 480;

    let (wav, wav_slots) = wav_fixture(9_617, RATE);
    let flac = reference("flac-48000-24.flac");
    let flac_slots = synthetic_flac_slots(24);
    let mp3 = reference(&format!("{mp3_name}.mp3"));
    let mp3_samples = mp3_reference(mp3_name, channels, rate);

    // Numbering determines the firmware's folder order. The playlist covers
    // all six directed format changes using one Play event.
    let tracks = [
        ("01.wav", &wav, wav_slots.len()),
        ("02.flac", &flac, flac_slots.len()),
        ("03.mp3", &mp3, mp3_samples.len()),
        ("04.wav", &wav, wav_slots.len()),
        ("05.mp3", &mp3, mp3_samples.len()),
        ("06.flac", &flac, flac_slots.len()),
        ("07.wav", &wav, wav_slots.len()),
    ];
    let total_slots = tracks.iter().map(|track| track.2).sum::<usize>();
    let media = tracks
        .iter()
        .map(|(name, data, _)| ((*name).into(), (*data).clone()))
        .collect();
    let mut nano = select_first_track(Nano::load(&player_elf()).unwrap(), media, settle);
    let before = nano.playback_probe();
    nano.input(Event::Play);
    let mut wire = Vec::new();
    let mut windows = Vec::new();
    let mut quiet_ticks = 0;
    for _ in 0..800 {
        let start_cycle = nano.cycles();
        let start_slot = wire.len();
        wire.extend(run_instructions(&mut nano, 240_000));
        let elapsed = nano.cycles() - start_cycle;
        windows.push((start_slot, wire.len(), elapsed));
        if wire.len() == start_slot && start_slot != 0 {
            quiet_ticks += 1;
            if quiet_ticks == 60 {
                break;
            }
        } else {
            quiet_ticks = 0;
        }
    }
    let after = nano.playback_probe();
    let status = nano.device_ntv1(2).unwrap();
    assert_eq!(
        &status[..5],
        &[4, RATE, 9617, 9617, 0],
        "{status:?} wire {}",
        wire.len()
    );
    assert_eq!(status[6], 0);
    let starts = after.dma_starts - before.dma_starts;
    assert!(
        wire.iter().any(|&slot| slot != 0),
        "no album PCM: {after:?}, NTV1 {:?}",
        nano.device_ntv1(2)
    );
    let begin = source_begin(&wire, &wav_slots);
    let end = begin + total_slots;
    assert!(
        end <= wire.len(),
        "short album PCM: expected {total_slots} slots, captured {} after startup, {starts} DMA starts",
        wire.len() - begin
    );

    // Locate the first track once. Each successor must begin at its exact
    // predicted offset even if the capture contains another matching marker.
    let mut offset = begin;
    for (name, _, slots) in tracks {
        if offset != begin {
            assert_ne!(
                ((offset - begin) / 2) % DMA_BLOCK,
                0,
                "{name}: aligned seam"
            );
        }
        let actual = &wire[offset..offset + slots];
        if name.ends_with(".mp3") {
            compare_mp3_slots(actual, &mp3_samples, name);
        } else {
            let expected = if name.ends_with(".wav") {
                &wav_slots
            } else {
                &flac_slots
            };
            for (slot, (actual, expected)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(actual, expected, "{name}: slot {slot}, {starts} DMA starts");
            }
        }
        offset += slots;
    }

    // An empty FIFO can leave holes in time with no corresponding wire slots.
    // Check cumulative cadence over the windows wholly inside the source PCM.
    let mut elapsed = 0;
    let mut frames = 0;
    for (start, stop, cycles) in windows {
        if start <= begin || stop >= end {
            continue;
        }
        elapsed += cycles;
        let captured = ((stop - start) / 2) as u64;
        frames += captured;
        let scaled = elapsed * u64::from(RATE);
        let scaled_window = cycles * u64::from(RATE);
        assert!(
            (scaled / SYSTEM_HZ..=scaled.div_ceil(SYSTEM_HZ)).contains(&frames)
                && (scaled_window / SYSTEM_HZ..=scaled_window.div_ceil(SYSTEM_HZ))
                    .contains(&captured),
            "I²S cadence interrupted near source frame {} ({starts} DMA starts)",
            (stop - begin) / 2
        );
    }
    assert!(frames > 0, "no active cadence windows");
    assert_eq!(starts, 1, "unexpected DMA transport restart: {after:?}");
    assert!(
        after.dma_arms > before.dma_arms + 1,
        "expected normal DMA rearms"
    );
    assert!(
        quiet_ticks >= 60 && !after.tx && after.dma_channels == 0,
        "album did not retire: {after:?}"
    );
    assert!(
        wire[end..].iter().all(|&slot| slot == 0),
        "extra PCM after the album"
    );
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_wav_48k_matches_synthesized_pcm() {
    let elf = player_elf();
    let (wav, expected) = wav_fixture(9_617, 48_000);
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
    let profile = read_player_profile(&mut nano, 3);
    assert_eq!(profile[0], u32::MAX, "WAV PCM bypasses Core B");
    assert!((1..349_526).contains(&profile[1]), "{profile:?}");
    assert!(profile[2] < 120_000, "{profile:?}");
    assert_eq!(profile[3], 0, "{profile:?}");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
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
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_browsing_stays_open_then_sleep_and_wake_pause() {
    let mut nano = Nano::load(&player_elf()).unwrap();
    run_instructions(&mut nano, 8_000_000);
    for event in [
        Event::Rotate(4), // Settings
        Event::Select,
        Event::Select,    // Edit Screen Timeout
        Event::Rotate(1), // 15 seconds
        Event::Select,
        Event::Back, // Home
    ] {
        nano.input(event);
        run_instructions(&mut nano, 4_000_000);
    }
    nano.input(Event::Rotate(-4)); // Player
    run_instructions(&mut nano, 4_000_000);

    let (wav, _) = wav_fixture(48_000 * 26, 48_000);
    let mut nano = select_track(nano, "SLEEP.WAV", wav);
    nano.input(Event::Play);
    assert!(
        (0..40).any(|_| {
            run_instructions(&mut nano, 500_000)
                .iter()
                .any(|&word| word != 0)
        }),
        "track did not start"
    );
    nano.input(Event::Back);
    for _ in 0..35 {
        run_instructions(&mut nano, 1_000_000);
    }
    let browser = *nano.frame();
    assert_eq!(
        browser[126] & 0x80,
        0x80,
        "OLED did not publish the selected browser row"
    );

    let start = nano.cycles();
    while nano.cycles() - start < 48_000_000 * 6 {
        run_instructions(&mut nano, 1_000_000);
    }
    assert_eq!(
        nano.frame()[128..],
        browser[128..],
        "browser closed while idle"
    );
    nano.input(Event::Play);
    for _ in 0..35 {
        run_instructions(&mut nano, 1_000_000);
    }
    let playing = *nano.frame();
    assert_ne!(playing[..128], browser[..128]);
    assert_eq!(playing[3] & 0x7f, 0x7f, "play glyph missing");
    let start = nano.cycles();
    while nano.cycles() - start < 48_000_000 * 16 {
        run_instructions(&mut nano, 1_000_000);
    }
    assert_eq!(nano.frame(), &[0; 512], "OLED did not time out");
    assert!(
        run_instructions(&mut nano, 1_000_000)
            .iter()
            .any(|&word| word != 0)
    );

    nano.input(Event::Play);
    for _ in 0..20 {
        run_instructions(&mut nano, 1_000_000);
    }
    let paused = nano.frame();
    assert_eq!(
        paused[13..128],
        playing[13..128],
        "wake lost Now Playing title"
    );
    assert_ne!(paused[2..9], playing[2..9], "pause icon missing");
    assert_eq!(paused[3..9], [127, 127, 0, 127, 127, 0]);
    nano.input(Event::Back);
    for _ in 0..35 {
        run_instructions(&mut nano, 1_000_000);
    }
    let resumed = nano.frame();
    for (i, (&before, &after)) in browser.iter().zip(resumed).enumerate() {
        // Time advanced while asleep and the active row now shows pause.
        if (130..137).contains(&i) {
            continue;
        }
        let mask = if (39..98).contains(&i) { 0xe0 } else { 0xff };
        assert_eq!(before & mask, after & mask, "browser changed at byte {i}");
    }
    assert_ne!(&browser[130..137], &resumed[130..137]);
    let status = nano.device_ntv1(98).unwrap();
    assert_eq!(status[0], 2, "paused output lost its session: {status:?}");
    assert!(
        status[2] < status[3],
        "test reached EOF before pausing: {status:?}"
    );
    assert!(
        run_instructions(&mut nano, 1_000_000)
            .iter()
            .all(|&word| word == 0)
    );
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_irq_pause_back_and_same_boot_restart() {
    let elf = player_elf();
    let expected = high_expected();
    let metrics_file = std::env::var_os("OPENDAC_METRICS_FILE");
    let mut nano = Nano::load(&elf).unwrap();
    if metrics_file.is_some() {
        nano.enable_stack_measurement();
    }
    let mut nano = select_track(nano, "PULSE.flac", HIGH96_FLAC.to_vec());
    let track_frame = *nano.frame();
    nano.input(Event::Play);

    // Allow one second of simulated time for cold start, including arena proof.
    // Wait for source PCM, then pause with Play and confirm TX holds silence.
    let mut wire = Vec::new();
    let mut started = false;
    for _ in 0..240 {
        let chunk = run_instructions(&mut nano, 100_000);
        if chunk.iter().any(|&word| word != 0) {
            started = true;
        }
        wire.extend(chunk);
        if started && wire.iter().filter(|&&word| word != 0).count() > 200 {
            break;
        }
    }
    assert!(
        started,
        "high-rate playback never started, {} wire words, native status {:?}",
        wire.len(),
        nano.device_ntv1(99)
    );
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

    // A physical hold browses. An explicit USB Stop must still retire playback.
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
    assert!(
        started,
        "high-rate warm restart never started, {} wire words, native status {:?}",
        back_wire.len(),
        nano.device_ntv1(99)
    );
    let back_start = nano.cycles();
    nano.input(Event::WheelPress);
    // The battery badge leaves room for four-pixel strips on a six-pixel pitch.
    // Sample until both segments arrive. Panel transfers are asynchronous
    // and a sector already in flight can delay a preview by one refresh.
    while nano.cycles() - back_start < 48_000 * 540 {
        back_wire.extend(run_instructions(&mut nano, 100_000));
        if nano.cycles() - back_start >= 48_000 * 300
            && [47, 53]
                .iter()
                .all(|&x| nano.frame()[x] & 0x7f == 0x1f && nano.frame()[x + 4] & 0x7f == 0)
        {
            break;
        }
    }
    // The first two strips have reached the OLED while the track is still active.
    // Page zero stores rows 0–7 in the bits of each column.
    for x in [47, 53] {
        assert_eq!(nano.frame()[x] & 0x7f, 0x1f);
        assert_eq!(nano.frame()[x + 4] & 0x7f, 0);
    }
    while nano.cycles() - back_start < 48_000 * 575 {
        back_wire.extend(run_instructions(&mut nano, 250_000));
    }
    nano.input(Event::WheelRelease);
    back_wire.extend(run_instructions(&mut nano, 1_000_000));
    assert_eq!(
        nano.device_ntv1(94).unwrap()[0],
        2,
        "wheel hold stopped playback"
    );
    // Return from the list to the queue and issue the legacy transport command.
    for (seq, event) in [(95, Event::Play), (96, Event::Back)] {
        nano.device_command(seq, Command::Input(event)).unwrap();
    }
    while nano.cycles() - back_start < 48_000_000 {
        back_wire.extend(run_instructions(&mut nano, 1_000_000));
    }
    let status = nano.device_ntv1(100).unwrap();
    back_wire.extend(nano.drain_wire());
    assert_eq!(status[0], 4, "USB Stop failed to retire: {status:?}");
    assert_eq!(status[1], 96_000);
    assert!(
        status[2] > 0 && status[2] < HIGH_FRAMES as u32,
        "USB Stop must stop before EOF: {status:?}"
    );
    assert_eq!(status[3], HIGH_FRAMES as u32);
    assert_eq!(
        (status[4], status[6], status[9]),
        (0, 0, 0),
        "USB Stop fault: {status:?}"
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

    // Panel publication can finish after audio retirement. Keep a separate
    // deadline and check that TX remains silent while the row is restored.
    while nano.frame() != &track_frame && nano.cycles() - back_start < 48_000_000 * 2 {
        assert!(
            run_instructions(&mut nano, 100_000)
                .iter()
                .all(|&word| word == 0),
            "wire active while restoring library row"
        );
    }
    assert_eq!(
        *nano.frame(),
        track_frame,
        "USB Stop did not restore library row"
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
    assert_eq!(mirror, track_frame, "USB Stop did not restore library row");
    assert!(
        nano.drain_wire().iter().all(|&word| word == 0),
        "wire active after USB Stop"
    );
    // Same-boot restart: the selected track is still current after USB Stop.
    nano.input(Event::Play);
    let restart_wire = play_collect(&mut nano, 220);
    verify_exact_wire(&restart_wire, &expected, "same-boot restart");
    if let Some(path) = metrics_file {
        use opendac_xtask::{memory::MIN_LOW_RX_FREE_BYTES, metrics};

        assert!(nano.playback_probe().stack_floors_intact);
        let peaks = nano.stack_watermarks().unwrap();
        let report =
            metrics::PlayerMetrics::collect(&elf, peaks.msp_peak_bytes, peaks.psp_peak_bytes)
                .unwrap();
        println!(
            "player: low RX free {} B (minimum {} B), Core A MSP peak {}/{} B, PSP peak {}/{} B (minimum free {} B each)",
            report.low_rx_free_bytes,
            MIN_LOW_RX_FREE_BYTES,
            report.msp_peak_bytes,
            metrics::MSP_BYTES,
            report.psp_peak_bytes,
            metrics::PSP_BYTES,
            metrics::MIN_STACK_FREE_BYTES,
        );
        std::fs::write(path, report.record()).expect("write linked player metrics");
    }
}
// The legacy host decoder goldens for the untrimmed 144000-frame fixtures
// (TX checksums 0x56028559 and 0x90406d5f) remain covered by
// board/tests/mp3_decode.rs. The linked IRQ player trims the LAME
// delay/padding to 132300 frames and runs the digital-only default at unity
// gain. Keep the exact TX checksums alongside the full independent PCM comparison.
#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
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
            #[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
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
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_flac_remaining_rate_and_precision_pairs_match_reference() {
    let elf = player_elf();
    for (rate, bits) in [(44_100, 16), (48_000, 24), (88_200, 16), (96_000, 16)] {
        let name = format!("flac-{rate}-{bits}.flac");
        let expected = synthetic_flac_slots(bits);
        let mut nano = boot_and_select_track(&elf, "PULSE.flac", reference(&name));
        let track_frame = *nano.frame();
        nano.input(Event::Play);
        let wire = play_collect(&mut nano, 150);
        verify_eof(&mut nano, track_frame, rate, SYNTHETIC_FLAC_FRAMES, &name);
        verify_exact_wire(&wire, &expected, &name);
    }
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_irq_full_volume_restart_matches_ffmpeg() {
    let elf = player_elf();
    verify_pinned_rollover(&elf);
    // FFmpeg decoded the 96 kHz PCM24 FLAC to stereo s32le, preserving the
    // 24 source bits in the high bits of each 32-bit wire slot.
    let expected: Vec<_> = include_bytes!("../src/nano/testdata/restart-96000-24.s32le")
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect();
    assert_eq!(expected.len(), 98_305 * 2);
    let restart_flac = include_bytes!("../src/nano/testdata/restart-96000-24.flac");
    // The short fixture can reach decoder EOF before the first rollover.
    // Use the longer stream to require actual CAL work during a stall.
    let cal_steps = verify_rollover_replay(&elf, "PULSE.flac", restart_flac, &expected);
    assert!(
        cal_steps > 0,
        "CAL did not execute during a foreground stall"
    );
    let mut nano = Nano::load(&elf).unwrap();
    // Reproduce the witness without OLED refresh traffic.
    nano.set_oled_acknowledge(false);
    nano.mount(vec![("PULSE.flac".into(), restart_flac.to_vec())])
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
    for _ in 0..2 {
        send(&mut nano, &mut seq, Event::Select);
        run(&mut nano, 600_000);
    }

    let idle_route = nano.playback_probe().route;
    let first_base = nano.wire_words();
    let mut first = Vec::new();
    send(&mut nano, &mut seq, Event::Play);
    let mut stop_requested = false;
    let mut stopped = None;
    for _ in 0..200 {
        first.extend(run(&mut nano, 220_000));
        let report = status(&mut nano, &mut seq);
        assert_eq!(report[4], 0, "first pass: {report:?}");
        if !stop_requested && report[0] == 2 && report[2] >= 5760 {
            for route in [1, 2] {
                seq += 1;
                assert_eq!(nano.device_ntc1(seq, Some(route)).unwrap(), (2, 1));
            }
            send(&mut nano, &mut seq, Event::Back);
            stop_requested = true;
        }
        if stop_requested && report[0] == 4 {
            let words = report[2] as usize * 2;
            assert!(
                words >= 5760 * 2 && words < expected.len(),
                "Back must interrupt playback: {report:?}"
            );
            assert_eq!(&report[1..4], &[96_000, report[2], 98_305]);
            first.extend(nano.drain_wire());
            verify_exact_wire(&first, &expected[..words], "pre-Back");
            stopped = Some(report);
            break;
        }
    }
    let stopped = stopped.expect("Back did not retire the first session");
    eprintln!("Back terminal {stopped:?}");
    assert_success(&stopped);
    replay::assert_shutdown(nano.codec_events(), &first, first_base, false);
    replay::assert_retired(&mut nano, idle_route);
    seq += 1;
    assert_eq!(nano.device_ntc1(seq, None).unwrap(), (2, 0));
    assert_eq!(status(&mut nano, &mut seq), stopped);
    seq += 1;
    assert_stack_watermarks(&mut nano, seq);

    nano.clear_codec_events();
    let has_gain = |nano: &Nano, code| {
        nano.codec_events()
            .iter()
            .any(|event| event.register == 0x090002 && event.value == code)
    };
    let restart_base = nano.wire_words();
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
            send(&mut nano, &mut seq, Event::Rotate(-100));
            full_gain_requested = true;
        }
        if restart_running && report[0] == 4 {
            assert!(
                full_gain_requested && has_gain(&nano, 0),
                "restart did not reach full codec volume"
            );
            assert_eq!(&report[1..4], &[96_000, 98_305, 98_305]);
            eprintln!("restart terminal {report:?}");
            assert_success(&report);
            restart.extend(nano.drain_wire());
            replay::assert_shutdown(nano.codec_events(), &restart, restart_base, false);
            replay::assert_retired(&mut nano, idle_route);
            for pair in nano
                .codec_events()
                .iter()
                .filter(|event| event.register == 0x090002)
                .collect::<Vec<_>>()
                .windows(2)
            {
                if pair[1].value < pair[0].value {
                    assert!(
                        pair[0].value - pair[1].value <= 4,
                        "codec gain step {pair:?}"
                    );
                    assert!(
                        pair[1].cycles - pair[0].cycles >= 20_000 * 48,
                        "codec gain interval {pair:?}"
                    );
                }
            }
            verify_exact_wire(&restart, &expected, "full-volume restart");
            return;
        }
    }
    panic!("timed out waiting for restart EOF");
}

pub fn assert_stack_watermarks(nano: &mut Nano, seq: u16) {
    let mut request = [0u8; 64];
    request[0] = 1;
    request[1] = 0x11;
    request[2..4].copy_from_slice(&seq.to_le_bytes());
    request[4] = 1;
    let reply = nano.device_exchange(&request).unwrap();
    assert_eq!(&reply[..4], &[1, 0x91, request[2], request[3]]);
    assert_eq!(&reply[4..8], b"SD01");
    let (msp, psp) = (&reply[56..60], &reply[60..64]);
    let msp = u32::from_le_bytes(msp.try_into().unwrap());
    let psp = u32::from_le_bytes(psp.try_into().unwrap());
    assert!((1..4096).contains(&msp), "MSP high-water {msp}");
    assert!((1..8192).contains(&psp), "PSP high-water {psp}");
}

pub fn assert_success(report: &[u32; 14]) {
    assert_eq!(
        (report[0], report[4], report[6], report[9], report[12]),
        (4, 0, 0, 0, 0)
    );
    let timing = report[7];
    assert!(timing >> 24 >= 8, "minimum IRQ FIFO margin {timing:#010x}");
    assert!(
        (1..=25 * 48).contains(&(timing & 0x00ff_ffff)),
        "IRQ rearm time {timing:#010x}"
    );
    assert_eq!(report[13] >> 16, 0xc000, "codec shutdown/first update");
    assert!(
        (1..30_000).contains(&(report[13] & 0xffff)),
        "first codec update time"
    );
}

fn verify_pinned_rollover(elf: &[u8]) {
    let expected: Vec<_> = (0..replay::PINNED_FRAMES as i32)
        .flat_map(|index| {
            [
                ((index * 913) % 65521 - 32760) * 41,
                ((index * 331) % 32749 - 16374) * 53,
            ]
            .map(|sample| (sample << 8) as u32)
        })
        .collect();
    verify_rollover_replay(elf, "PINNED.flac", replay::PINNED_FLAC, &expected);
}

fn verify_rollover_replay(elf: &[u8], name: &str, flac: &[u8], expected: &[u32]) -> u64 {
    let mut nano = boot_and_select_track(elf, name, flac.to_vec());
    let row = *nano.frame();
    let idle_route = nano.playback_probe().route;
    nano.clear_codec_events();
    let wire_base = nano.wire_words();
    nano.enable_rollover_replay();
    nano.input(Event::Play);
    let wire = play_collect(&mut nano, 120);
    let timing = nano.finish_rollover_replay();

    verify_exact_wire(&wire, expected, name);
    verify_eof(&mut nano, row, 96_000, expected.len() / 2, name);
    assert_success(&nano.device_ntv1(3).unwrap());
    replay::assert_shutdown(nano.codec_events(), &wire, wire_base, false);
    replay::assert_retired(&mut nano, idle_route);

    assert!(!timing.underrun, "modeled TX FIFO underrun");
    assert!(timing.foreground_stalls >= 4);
    assert!(timing.foreground_cycles > 0);
    assert!(timing.rollovers.len() >= timing.foreground_stalls);
    let mut max_rearm = 0;
    let mut max_request = 0;
    let mut min_margin = u64::MAX;
    for rollover in &timing.rollovers {
        let entry = rollover.irq_entry.expect("no DMA IRQ at rollover");
        let (arm, fifo) = rollover.arm.expect("no DMA IRQ rearm at rollover");
        let (sample, words) = rollover.fifo_sample.expect("no FIFO witness at rollover");
        assert!(rollover.terminal <= entry && entry <= sample && sample <= arm);
        assert!(arm <= rollover.acceptance);
        assert!(fifo >= 8, "{rollover:?}");
        assert!((1..=25 * 48).contains(&(arm - entry)), "{rollover:?}");
        let request = rollover.request.expect("no DMA request at rollover");
        assert!((rollover.terminal..=rollover.acceptance).contains(&request));
        assert!(rollover.acceptance - request <= 25 * 48, "{rollover:?}");
        // Reserve one word for an in-flight slot at the FIFO level sample.
        let conservative_fifo_cycles = u64::from(words.saturating_sub(1)) * 250;
        assert!(
            rollover.acceptance - sample < conservative_fifo_cycles,
            "{rollover:?}"
        );
        max_rearm = max_rearm.max(arm - entry);
        max_request = max_request.max(rollover.acceptance - request);
        min_margin = min_margin.min(conservative_fifo_cycles - (rollover.acceptance - sample));
    }
    eprintln!(
        "{name}: {} rollovers, {} stalls ({} cycles), {} CAL steps during stalls, \
         modeled cycles: max IRQ-to-arm {max_rearm}, max request-to-acceptance {max_request}, \
         min conservative FIFO margin {min_margin}",
        timing.rollovers.len(),
        timing.foreground_stalls,
        timing.foreground_cycles,
        timing.cal_steps_during_stalls,
    );
    timing.cal_steps_during_stalls
}

#[test]
#[ignore = "requires a linked IRQ player ELF and a release build"]
fn linked_gapless_repeated_formats() {
    let elf = player_elf();
    let (wav, expected) = wav_fixture(9_617, 48_000);
    for (ext, file, samples, rate) in [
        ("WAV", wav, expected, 48_000),
        ("FLAC", HIGH96_FLAC.to_vec(), high_expected(), 96_000),
        ("FLAC", HIGH88_FLAC.to_vec(), high_expected(), 88_200),
        (
            "MP3",
            read_fixture("board/tests/fixtures/mp3-pulse.mp3"),
            vec![],
            44_100,
        ),
    ] {
        let media = (1..=2)
            .map(|i| (format!("0{i}.{ext}"), file.clone()))
            .collect();
        let mut nano = select_first_track(Nano::load(&elf).unwrap(), media, 5);
        nano.input(Event::Play);
        let wire = play_collect(&mut nano, 560);
        let status = nano.device_ntv1(2).unwrap();
        assert_eq!(status[6], 0, "{rate}: {status:?}");
        assert_eq!(status[1], rate);
        assert_eq!(nano.playback_probe().dma_starts, 1, "{rate}: {status:?}");
        if ext == "MP3" {
            verify_mp3_wire(&wire, &mp3_reference("mp3-pulse", 2, 44_100).repeat(2), ext);
        } else {
            verify_exact_wire(&wire, &samples.repeat(2), ext);
        }
    }
}

#[test]
#[ignore = "requires a linked IRQ player ELF and a release build"]
fn linked_gapless_rate_change_restarts() {
    let (wav, expected) = wav_fixture(9617, 48_000);
    let mut nano = select_first_track(
        Nano::load(&player_elf()).unwrap(),
        vec![
            ("01.WAV".into(), wav),
            (
                "02.MP3".into(),
                read_fixture("board/tests/fixtures/mp3-pulse.mp3"),
            ),
        ],
        5,
    );
    let idle = nano.playback_probe();
    nano.set_host_muted(false);
    nano.input(Event::Play);
    let mut wire = vec![];
    let mut rates = Vec::new();
    let mut routes = [None; 2];
    for _ in 0..240 {
        wire.extend(run_instructions(&mut nano, 1_000_000));
        for chunk in nano.drain_host() {
            if rates.last() != Some(&chunk.rate_hz) {
                rates.push(chunk.rate_hz);
            }
        }
        let probe = nano.playback_probe();
        if probe.tx && probe.dma_channels != 0 {
            let transport = probe.dma_starts - idle.dma_starts;
            assert!((1..=2).contains(&transport), "{probe:?}");
            routes[transport as usize - 1].get_or_insert(probe.route);
        }
    }
    assert_eq!(rates, [48_000, 44_100]);
    let [Some(wav_route), Some(mp3_route)] = routes else {
        panic!("missing live transport: {routes:x?}");
    };
    assert_ne!(
        wav_route[..3],
        mp3_route[..3],
        "clock routing did not change"
    );
    assert_eq!(nano.playback_probe().dma_starts, idle.dma_starts + 2);
    let status = nano.device_ntv1(2).unwrap();
    assert_eq!(
        &status[..5],
        &[4, 44_100, MP3_FRAMES as u32, MP3_FRAMES as u32, 0]
    );
    assert_eq!((status[6], status[9]), (0, 0), "{status:?}");
    replay::assert_retired(&mut nano, idle.route);
    eprintln!(
        "WAV→MP3: host rates {rates:?}, routes {wav_route:x?} → {mp3_route:x?} → idle {:x?}, NTV1 {status:?}",
        idle.route
    );
    let at = source_begin(&wire, &expected) + expected.len();
    verify_exact_wire(&wire[..at + 960], &expected, "WAV before rate change");
    verify_mp3_wire(
        &wire[at..],
        &mp3_reference("mp3-pulse", 2, 44_100),
        "MP3 after rate change",
    );
}

#[test]
#[ignore = "requires the split player ELF"]
fn linked_separate_cal_module_layout() {
    use opendac_xtask::elf::{Elf, PT_LOAD};
    use opendac_xtask::sha256;

    let image = player_elf();
    let elf = Elf::parse(&image).unwrap();
    if elf.symbols_named("__cal_module_load").is_empty() {
        return;
    }
    let section = elf
        .section_by_name(".cal_module")
        .expect("missing companion section");
    let module = elf.section_slice(section).unwrap();
    assert_eq!(section.flags & 2, 0);
    let loads = elf.segments.iter().filter(|s| s.kind == PT_LOAD);
    let segment = loads.clone().find(|s| s.vaddr == 0x0305_0000).unwrap();
    let extension = elf.section_by_name(".core_a_extension");
    assert_eq!(loads.count(), 1 + usize::from(extension.is_some()));
    let rx = elf.segment_data(segment).unwrap();
    assert_eq!(
        (segment.vaddr, segment.paddr, segment.memsz),
        (0x0305_0000, 0x0305_0000, 229_376)
    );
    assert_eq!(rx.len(), 229_376);
    assert!(elf.section_by_name(".cal_payload").is_none());
    assert!(!rx.windows(module.len()).any(|bytes| bytes == module));
    let proof = elf.section_by_name(".high_page").unwrap();
    assert_eq!((proof.addr, proof.size), (0x0308_7000, 4096));
    let exidx = elf.section_by_name(".ARM.exidx").unwrap();
    let low_end = exidx.addr + exidx.size;
    let low_bytes = low_end - segment.vaddr;
    let gap = proof.addr - low_end;
    assert!(
        rx[low_bytes as usize..(proof.addr - segment.vaddr) as usize]
            .iter()
            .all(|&byte| byte == 0)
    );
    use opendac::nano_layout::{CAL_RX_BASE, CATALOG_BYTES};
    let symbol = |name| elf.symbols_named(name)[0].value;
    let load = 0x0302_4000;
    let size = module.len() as u32;
    let source = if let Some(extension) = extension {
        let start = 0x0303_2000;
        let bytes = 40 * 1024;
        assert_eq!(
            (extension.addr, extension.size, extension.flags),
            (start, bytes, 6)
        );
        let extension_load = elf
            .segments
            .iter()
            .find(|s| s.kind == PT_LOAD && s.vaddr == start)
            .unwrap();
        assert_eq!(
            (
                extension_load.paddr,
                extension_load.memsz,
                extension_load.filesz,
                extension_load.flags
            ),
            (start, bytes, bytes, 5),
        );
        let ext = elf.segment_data(extension_load).unwrap();
        let used = (symbol("__core_a_extension_used_end") - start) as usize;
        assert!(used > 0 && ext[used..].iter().all(|&byte| byte == 0));
        let catalog = symbol("__catalog_start");
        assert_eq!(
            (catalog, symbol("__catalog_end")),
            (0x0103_f000, 0x0105_f000)
        );
        assert!(CAL_RX_BASE + size <= catalog);
        assert!(load + size <= start);
        assert_eq!(symbol("__companion_end"), start + bytes);
        assert_eq!(symbol("__foreground_start"), 0x0304_e000);
        load
    } else {
        load + CATALOG_BYTES
    };
    for (name, address) in [
        ("__cal_module_load", load),
        ("__cal_module_bytes", size),
        ("__cal_rx_source", source),
        ("__cal_rx_limit", source + size),
        ("__cal_rx_base", CAL_RX_BASE),
        ("__cal_rx_end", CAL_RX_BASE + size),
    ] {
        assert_eq!(symbol(name), address, "{name}");
    }
    for name in [
        "opendac_decode_core_reset",
        "opendac_decode_core_fault",
        "opendac_decode_core_fault_park",
        "cal_payload_worker_entry",
    ] {
        let address = symbol(name);
        assert_eq!(address & 1, 1, "{name}");
        assert!((source..source + size).contains(&address), "{name}");
    }
    let mut nano = Nano::load(&image).unwrap();
    let (handoff, retained, execution) = nano.cal_module_ram().unwrap();
    assert!(execution.iter().all(|&byte| byte == 0));
    if extension.is_some() {
        assert!(handoff.is_empty());
        assert_eq!(retained, module);
        assert!(nano.catalog_ram().iter().all(|&byte| byte == 0));
    } else {
        assert_eq!(handoff, module);
    }
    println!(
        "Core A low RX {low_bytes} B, pre-proof gap {gap} B, player load {} B, CAL {} B, player RX SHA-256 {}",
        rx.len(),
        module.len(),
        sha256::digest(rx)
    );
}

#[test]
#[ignore = "requires the split player ELF"]
fn linked_separate_cal_module_absent_retires_silently() {
    let mut nano = Nano::load(&player_elf()).unwrap();
    if nano.cal_module_ram().is_none() {
        return;
    }
    cal_source_mut_after_reset(&mut nano).fill(0);
    let nano = select_track(
        nano,
        "PULSE.flac",
        read_fixture("board/tests/fixtures/pulse.flac"),
    );
    verify_silent_fault(nano, 8, None, "missing separate CAL module");
}

#[test]
#[ignore = "requires the split player ELF"]
fn linked_separate_cal_module_damage() {
    let elf = player_elf();
    for sample in 0..3 {
        let mut nano = Nano::load(&elf).unwrap();
        if nano.cal_module_ram().is_none() {
            return;
        }
        let source = cal_source_mut_after_reset(&mut nano);
        let index = [0, source.len() / 2, source.len() - 1][sample];
        source[index] ^= 1;
        let nano = select_track(
            nano,
            "PULSE.flac",
            read_fixture("board/tests/fixtures/pulse.flac"),
        );
        verify_silent_fault(nano, 8, None, "damaged separate CAL module");
    }
}

// Legacy images verify the source copied by Reset at playback start.
// For paired images let Reset finish its companion check before injecting
// a retained-source fault, so these tests still reach playback recovery.
fn cal_source_mut_after_reset(nano: &mut Nano) -> &mut [u8] {
    let in_place = nano.cal_module_ram().unwrap().0.is_empty();
    if in_place {
        nano.run(300_000).unwrap();
    }
    let (handoff, retained, _) = nano.cal_module_ram().unwrap();
    if in_place { retained } else { handoff }
}

#[test]
#[ignore = "requires the split player ELF"]
fn linked_separate_cal_module_startup_and_restart() {
    let elf = player_elf();
    let mut fresh = Nano::load(&elf).unwrap();
    let Some((load, retained, _)) = fresh.cal_module_ram() else {
        return;
    };
    let in_place = load.is_empty();
    let module = if in_place { retained } else { load }.to_vec();
    for (name, fixture, rate, frames) in [
        ("PULSE.mp3", "mp3-pulse.mp3", 44_100, MP3_FRAMES),
        ("PULSE.flac", "pulse.flac", 48_000, PULSE_WORDS / 2),
    ] {
        let mut nano = Nano::load(&elf).unwrap();
        let (load, stage, run) = nano.cal_module_ram().unwrap();
        if in_place {
            assert!(load.is_empty());
            assert_eq!(stage, module);
        } else {
            assert_eq!(load, module);
            stage.fill(0x5a); // Model dirty RAM left by Loader.
        }
        assert!(run.iter().all(|&byte| byte == 0));

        // Complete Reset before mounting the card.
        assert!(run_instructions(&mut nano, 300_000).is_empty());
        let (load, stage, run) = nano.cal_module_ram().unwrap();
        assert_eq!(stage, module);
        assert!(run.iter().all(|&byte| byte == 0));

        if !in_place {
            // Discard the Loader copy before the legacy catalog takes ownership.
            load.fill(0xa5);
        }
        let mut nano = select_track(
            nano,
            name,
            read_fixture(&format!("board/tests/fixtures/{fixture}")),
        );
        let catalog_fill = if in_place { 0 } else { 0xa5 };
        assert!(
            nano.catalog_ram()[..module.len()]
                .iter()
                .any(|&byte| byte != catalog_fill)
        );
        let stage_matches = nano.cal_module_ram().unwrap().1 == module;
        assert!(stage_matches, "{name}: staging changed during mount");
        let track_frame = *nano.frame();
        for pass in 0..3 {
            nano.device_command(90 + pass, Command::Input(Event::Play))
                .unwrap();
            if pass == 1 {
                assert!(
                    (0..240).any(|_| {
                        run_instructions(&mut nano, 100_000)
                            .iter()
                            .any(|&word| word != 0)
                    }),
                    "{name}: restart produced no signal"
                );
                nano.device_command(70, Command::Input(Event::Back))
                    .unwrap();
                for _ in 0..30 {
                    run_instructions(&mut nano, 1_000_000);
                }
                assert_eq!(*nano.frame(), track_frame);
                let status = nano.device_ntv1(71).unwrap();
                assert_eq!(
                    (status[0], status[4], status[9]),
                    (4, 0, 0),
                    "{name}: {status:?}"
                );
                assert!(
                    status[2] > 0 && status[2] < frames as u32,
                    "{name}: {status:?}"
                );
            } else {
                let wire = play_collect(&mut nano, 120);
                verify_eof(&mut nano, track_frame, rate, frames, name);
                if rate == 44_100 {
                    verify_mp3_wire(&wire, &mp3_reference("mp3-pulse", 2, 44_100), name);
                } else {
                    verify_exact_wire(&wire, &flac_reference("pulse"), name);
                }
            }

            assert!(nano.playback_probe().cal_idle);
            let (_, stage, run) = nano.cal_module_ram().unwrap();
            assert_eq!(stage, module);
            assert_eq!(run, module);
            // Require the next playback to stage again, even with retained SRAM.
            if pass < 2 {
                run.fill(0);
            }
        }
    }
}
