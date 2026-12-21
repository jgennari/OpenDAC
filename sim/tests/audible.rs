//! Linked audible playback and Live EP0 control for the dual-core Nano model.
use echolab::live::{Command, FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY, Reply};
use echolab::ui::Event;
use echolab_sim::nano::{HostAudio, Nano};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .into()
}

fn player_elf() -> Vec<u8> {
    let path = std::env::var_os("NANO_RX")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target/m3-hw/thumbv7m-none-eabi/release/menu"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

struct HostCapture {
    pcm: Vec<i16>,
    rates: Vec<u32>,
    ended: usize,
    wire: Vec<u32>,
}

impl HostCapture {
    fn new() -> Self {
        Self {
            pcm: Vec::new(),
            rates: Vec::new(),
            ended: 0,
            wire: Vec::new(),
        }
    }

    fn drain(&mut self, nano: &mut Nano) {
        for HostAudio { rate_hz, pcm } in nano.drain_host() {
            if !self.rates.contains(&rate_hz) {
                self.rates.push(rate_hz);
            }
            self.pcm.extend(pcm);
        }
        if nano.take_host_stream_ended() {
            self.ended += 1;
        }
        self.wire.extend(nano.drain_wire());
    }

    fn advance(&mut self, nano: &mut Nano, instructions: u32) {
        nano.run(instructions).unwrap();
        self.drain(nano);
    }
}

fn boot_live(elf: &[u8], media: Vec<(String, Vec<u8>)>) -> Nano {
    let mut nano = Nano::load(elf).unwrap();
    if !media.is_empty() {
        nano.mount(media).unwrap();
    }
    nano.live_enumerate().unwrap();
    nano.run(16_000_000).unwrap();
    nano.drain();
    nano.drain_wire();
    nano.drain_host();
    nano
}

fn live_input(nano: &mut Nano, seq: u16, event: Event) {
    assert_eq!(
        nano.live_command(seq, Command::Input(event)).unwrap(),
        Reply::Ack
    );
}

fn select_track(nano: &mut Nano, seq_base: u16, instructions_per_step: u32) {
    for step in 0..3 {
        live_input(nano, seq_base + step, Event::Select);
        nano.run(instructions_per_step).unwrap();
        nano.drain();
        nano.drain_wire();
        nano.drain_host();
    }
}

fn wav_fixture(frames: usize) -> (Vec<u8>, Vec<i16>) {
    let data_size = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + data_size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(48_000_u32.to_le_bytes());
    wav.extend(192_000_u32.to_le_bytes());
    wav.extend(4_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_size.to_le_bytes());
    for frame in 0..frames {
        let (left, right) = if frame % 240 < 120 {
            (2048i16, -1024i16)
        } else {
            (-2048i16, 1024i16)
        };
        wav.extend(left.to_le_bytes());
        wav.extend(right.to_le_bytes());
    }
    (wav, Vec::new())
}

fn pack_pcm24(sample: i32) -> u32 {
    (sample.clamp(-0x80_0000, 0x7f_ffff) << 6) as u32
}

fn slot_to_pcm16(word: u32) -> i16 {
    ((word as i32 >> 14).clamp(i32::from(i16::MIN), i32::from(i16::MAX))) as i16
}

/// Expected admitted host PCM for the menu's 15% starting volume on the
/// non-digital direct path (one gain step per source frame).
fn expected_wav_host_pcm(frames: usize) -> Vec<i16> {
    let mut pcm = Vec::with_capacity(frames * 2);
    let mut gain = 0i32;
    for frame in 0..frames {
        let (left, right) = if frame % 240 < 120 {
            (2048i32, -1024i32)
        } else {
            (-2048i32, 1024i32)
        };
        gain += 1;
        gain = gain.min(19);
        for sample in [left, right] {
            let aligned = sample << 16;
            let packed = pack_pcm24(((aligned >> 8) * gain) >> 7);
            pcm.push(slot_to_pcm16(packed));
        }
    }
    pcm
}

const AUDIBLE44_FLAC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/nano/testdata/audible44.flac"
));
const AUDIBLE88_FLAC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/nano/testdata/audible88.flac"
));
const AUDIBLE96_FLAC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/nano/testdata/audible96.flac"
));

fn expected_high_rate(frames: usize) -> (Vec<i16>, Vec<u32>) {
    let mut host = Vec::with_capacity(frames * 2);
    let mut wire = Vec::with_capacity(frames * 2);
    let mut gain = 0i32;
    for frame in 0..frames {
        let (left, right) = if frame % 240 < 120 {
            (1_000_000i32, -500_000i32)
        } else {
            (-1_000_000i32, 500_000i32)
        };
        gain += 1;
        gain = gain.min(19);
        for sample in [left, right] {
            let packed = (sample * gain) >> 7;
            let word = pack_pcm24(packed);
            wire.push(word);
            host.push(slot_to_pcm16(word));
        }
    }
    (host, wire)
}

fn wait_terminal(
    nano: &mut Nano,
    capture: &mut HostCapture,
    seq: &mut u16,
    max: usize,
) -> [u32; 14] {
    for _ in 0..max {
        capture.advance(nano, 500_000);
        let status = nano.live_ntv1(*seq).unwrap();
        capture.drain(nano);
        *seq = seq.wrapping_add(1);
        if matches!(status[0], 4..=6) {
            return status;
        }
    }
    panic!("native playback did not reach a terminal phase");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn live_ep0_enumerates_and_ntc1_modes_round_trip() {
    let elf = player_elf();
    let mut nano = Nano::load(&elf).unwrap();
    nano.live_enumerate().unwrap();
    assert_eq!(nano.live_ntc1(1, None).unwrap(), (1, 0));
    assert_eq!(nano.live_ntc1(2, Some(2)).unwrap(), (2, 0));
    assert_eq!(nano.live_ntc1(3, None).unwrap(), (2, 0));
    assert_eq!(nano.live_ntc1(4, Some(1)).unwrap(), (1, 0));
    assert_eq!(nano.live_ntc1(5, None).unwrap(), (1, 0));
    assert_eq!(nano.live_ntc1(6, Some(0)).unwrap(), (0, 0));
    assert_eq!(nano.live_ntc1(7, None).unwrap(), (0, 0));
    assert_eq!(nano.live_ntc1(8, Some(1)).unwrap(), (1, 0));
    nano.run(24_000_000).unwrap();
    nano.drain();
    let diag = nano.live_diagnostics(20).unwrap();
    assert_ne!(diag.flags & FLAG_OLED_HEALTHY, 0);
    assert_ne!(diag.flags & FLAG_AUDIO_AVAILABLE, 0);
    // Live input events round-trip through the control endpoint.
    let before = nano.live_diagnostics(21).unwrap();
    live_input(&mut nano, 22, Event::Rotate(1));
    nano.run(200_000).unwrap();
    let after = nano.live_diagnostics(23).unwrap();
    assert_eq!(after.inputs, before.inputs.wrapping_add(1));
    assert_ne!(after.revision, before.revision);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_mode2_wav_direct_playback_restart_and_guards() {
    let elf = player_elf();
    let frames = 9_617;
    let (wav, _) = wav_fixture(frames);
    let expected = expected_wav_host_pcm(frames);
    let mut nano = boot_live(&elf, vec![("TEST.wav".into(), wav)]);
    let mut seq = 100;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.live_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    let wire_base = nano.wire_words();
    let mut capture = HostCapture::new();
    live_input(&mut nano, seq, Event::Play);
    seq += 1;
    // Busy mode changes are rejected while playback is active.
    let mut saw_busy = false;
    let mut status;
    for _ in 0..80 {
        capture.advance(&mut nano, 200_000);
        status = nano.live_ntv1(seq).unwrap();
        capture.drain(&mut nano);
        seq += 1;
        if status[0] == 2 {
            assert_eq!(nano.live_ntc1(seq, Some(1)).unwrap(), (2, 1));
            seq += 1;
            assert_eq!(nano.live_ntc1(seq, Some(0)).unwrap(), (2, 1));
            seq += 1;
            assert_eq!(nano.live_ntc1(seq, None).unwrap(), (2, 0));
            seq += 1;
            saw_busy = true;
            break;
        }
        if matches!(status[0], 4..=6) {
            break;
        }
    }
    assert!(saw_busy, "did not observe active playback phase 2");
    status = wait_terminal(&mut nano, &mut capture, &mut seq, 120);
    eprintln!(
        "WAV mode2 terminal {status:?}, host frames {}, rates {:?}, ended {}, events {}",
        capture.pcm.len() / 2,
        capture.rates,
        capture.ended,
        nano.codec_events().len()
    );
    assert_eq!(status[0], 4, "WAV playback failed: {status:?}");
    assert_eq!(status[1], 48_000);
    assert_eq!(status[2], frames as u32);
    assert_eq!(status[4], 0);
    assert_ne!(
        status[13] & (1 << 31),
        0,
        "timed HP shutdown was not reported"
    );
    assert_eq!(capture.rates, vec![48_000]);
    assert_eq!(capture.ended, 1);
    assert!(!nano.codec_unmuted());

    // Align the admitted host stream to the first source frame. Pre-roll wire
    // silence may be admitted after unmute before source PCM starts.
    let start = capture
        .pcm
        .windows(expected.len())
        .position(|window| window == expected.as_slice())
        .expect("admitted host PCM did not contain the expected ramped WAV");
    assert!(capture.pcm[..start].iter().all(|&sample| sample == 0));
    assert!(
        capture.pcm[start + expected.len()..]
            .iter()
            .all(|&sample| sample == 0)
    );
    // Wire capture remains separately observable and matches the same source.
    assert!(!capture.wire.is_empty());

    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xac)
        .expect("missing verified unmute write");
    assert_eq!(
        events[unmute].host_frames, 0,
        "PCM admitted before verified unmute"
    );
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xab)
        .map(|(index, _)| index)
        .expect("missing stop mute write");
    let hp_down = events
        .iter()
        .enumerate()
        .skip(mute + 1)
        .find(|(_, event)| event.register == 0x020000 && event.value == 0xb6)
        .map(|(index, _)| index)
        .expect("missing HP power-down write");
    let asp_down = events
        .iter()
        .enumerate()
        .skip(hp_down + 1)
        .find(|(_, event)| event.register == 0x020000 && event.value == 0xf6)
        .map(|(index, _)| index)
        .expect("missing ASP power-down write");
    assert!(events[hp_down].cycles - events[mute].cycles >= 150_000 * 48);
    assert!(events[asp_down].cycles - events[hp_down].cycles >= 100_000 * 48);
    let total_host_frames = (capture.pcm.len() / 2) as u64;
    assert_eq!(events[mute].host_frames, total_host_frames);
    let silence_from = (events[mute].wire_words - wire_base) as usize;
    let silence_to = (events[asp_down].wire_words - wire_base) as usize;
    assert!(silence_from <= silence_to);
    assert!(silence_to <= capture.wire.len());
    assert!(
        capture.wire[silence_from..silence_to]
            .iter()
            .all(|&word| word == 0),
        "non-silent wire during HP shutdown guard"
    );

    // Same-boot restart after EOF. The previous terminal report remains
    // visible until the new session transitions out of FINISHED.
    nano.clear_codec_events();
    let mut second = HostCapture::new();
    live_input(&mut nano, seq, Event::Play);
    seq += 1;
    let mut status = [0u32; 14];
    let mut started = false;
    for _ in 0..120 {
        second.advance(&mut nano, 200_000);
        status = nano.live_ntv1(seq).unwrap();
        second.drain(&mut nano);
        seq += 1;
        if status[0] != 4 {
            started = true;
        }
        if started && matches!(status[0], 4..=6) {
            break;
        }
    }
    assert!(started, "restart did not start a new session: {status:?}");
    assert_eq!(status[0], 4, "restart failed: {status:?}");
    let start = second
        .pcm
        .windows(expected.len())
        .position(|window| window == expected.as_slice())
        .expect("restart did not replay source PCM");
    assert!(second.pcm[..start].iter().all(|&sample| sample == 0));
    assert_eq!(status[2], frames as u32);
    assert_eq!(nano.live_ntc1(seq, Some(1)).unwrap(), (1, 0));
    seq += 1;
    assert_eq!(nano.live_ntc1(seq, None).unwrap(), (1, 0));
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_mode2_high_rate_96k_irq_matches_reference() {
    let elf = player_elf();
    let frames = 19_200usize;
    let (expected_host, expected_wire) = expected_high_rate(frames);
    let mut nano = boot_live(&elf, vec![("AUDIBLE.flac".into(), AUDIBLE96_FLAC.to_vec())]);
    let mut seq = 300;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.live_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    let mut capture = HostCapture::new();
    live_input(&mut nano, seq, Event::Play);
    seq += 1;
    let status = wait_terminal(&mut nano, &mut capture, &mut seq, 240);
    eprintln!(
        "96k mode2 terminal {status:?}, host frames {}, rates {:?}, ended {}, wire words {}",
        capture.pcm.len() / 2,
        capture.rates,
        capture.ended,
        capture.wire.len()
    );
    assert_eq!(status[0], 4, "96k playback failed: {status:?}");
    assert_eq!(status[1], 96_000);
    assert_eq!(status[2], frames as u32);
    assert_eq!(status[3], frames as u32);
    assert_eq!(status[4], 0);
    assert_eq!(status[13], 1 << 31, "timed HP shutdown was not reported");
    assert_eq!(capture.rates, vec![96_000]);
    assert_eq!(capture.ended, 1);

    let host_start = capture
        .pcm
        .windows(expected_host.len())
        .position(|window| window == expected_host.as_slice())
        .expect("admitted 96 kHz host PCM differs from the ramped reference");
    assert!(capture.pcm[..host_start].iter().all(|&sample| sample == 0));
    assert!(
        capture.pcm[host_start + expected_host.len()..]
            .iter()
            .all(|&sample| sample == 0)
    );
    let wire_start = capture
        .wire
        .windows(expected_wire.len())
        .position(|window| window == expected_wire.as_slice())
        .expect("96 kHz wire PCM differs from the ramped reference");
    assert!(capture.wire[..wire_start].iter().all(|&word| word == 0));
    assert!(
        capture.wire[wire_start + expected_wire.len()..]
            .iter()
            .all(|&word| word == 0)
    );

    // The linked IRQ session still follows the codec guard sequence.
    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xac)
        .expect("missing verified unmute write");
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xab)
        .map(|(index, _)| index)
        .expect("missing stop mute write");
    let hp_down = events
        .iter()
        .enumerate()
        .skip(mute + 1)
        .find(|(_, event)| event.register == 0x020000 && event.value == 0xb6)
        .map(|(index, _)| index)
        .expect("missing HP power-down write");
    let asp_down = events
        .iter()
        .enumerate()
        .skip(hp_down + 1)
        .find(|(_, event)| event.register == 0x020000 && event.value == 0xf6)
        .map(|(index, _)| index)
        .expect("missing ASP power-down write");
    assert!(events[hp_down].cycles - events[mute].cycles >= 150_000 * 48);
    assert!(events[asp_down].cycles - events[hp_down].cycles >= 100_000 * 48);
    assert_eq!(events[unmute].host_frames, 0);
    assert_eq!(events[mute].host_frames, (capture.pcm.len() / 2) as u64);
    assert_eq!(nano.live_ntc1(seq, Some(1)).unwrap(), (1, 0));
    seq += 1;
    assert_eq!(nano.live_ntc1(seq, None).unwrap(), (1, 0));
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_mode2_unmute_readback_fault_retires_silent() {
    let elf = player_elf();
    let (wav, _) = wav_fixture(9_617);
    let mut nano = boot_live(&elf, vec![("TEST.wav".into(), wav)]);
    let mut seq = 500;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.live_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    nano.set_unmute_readback_fault(true);
    let mut capture = HostCapture::new();
    live_input(&mut nano, seq, Event::Play);
    seq += 1;
    let status = wait_terminal(&mut nano, &mut capture, &mut seq, 160);
    eprintln!(
        "unmute fault terminal {status:?}, host frames {}, events {}",
        capture.pcm.len() / 2,
        nano.codec_events().len()
    );
    assert_eq!(status[0], 5, "unmute fault should fail cleanly: {status:?}");
    assert_eq!(status[2], 0);
    assert_eq!(status[4], 67);
    assert_eq!(status[9], 0);
    assert!(capture.pcm.is_empty(), "failed unmute admitted host audio");

    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xac)
        .expect("missing failed unmute write");
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xab)
        .map(|(index, _)| index)
        .expect("missing emergency mute write");
    assert!(events[mute].cycles - events[unmute].cycles < 20_000 * 48);
    let hp_down = events
        .iter()
        .enumerate()
        .skip(mute + 1)
        .find(|(_, event)| event.register == 0x020000 && event.value == 0xb6)
        .map(|(index, _)| index)
        .expect("missing HP power-down write");
    let asp_down = events
        .iter()
        .enumerate()
        .skip(hp_down + 1)
        .find(|(_, event)| event.register == 0x020000 && event.value == 0xf6)
        .map(|(index, _)| index)
        .expect("missing ASP power-down write");
    assert!(events[hp_down].cycles - events[mute].cycles >= 150_000 * 48);
    assert!(events[asp_down].cycles - events[hp_down].cycles >= 100_000 * 48);
    assert!(
        events
            .iter()
            .any(|event| event.register == 0x020000 && event.value == 0xfe)
    );
    assert!(
        events
            .iter()
            .rev()
            .any(|event| event.register == 0x090003 && event.value == 0xab)
    );
    nano.set_unmute_readback_fault(false);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_mode2_stuck_dma_quarantines_and_mutes() {
    let elf = player_elf();
    let mut nano = boot_live(&elf, vec![("AUDIBLE.flac".into(), AUDIBLE96_FLAC.to_vec())]);
    let mut seq = 700;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.live_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    let mut capture = HostCapture::new();
    live_input(&mut nano, seq, Event::Play);
    seq += 1;
    let mut injected = false;
    let mut status = [0u32; 14];
    let mut terminal = false;
    for _ in 0..240 {
        capture.advance(&mut nano, 250_000);
        status = nano.live_ntv1(seq).unwrap();
        capture.drain(&mut nano);
        seq += 1;
        if !injected && status[0] == 2 && nano.codec_unmuted() && !capture.pcm.is_empty() {
            nano.inject_stuck_dma();
            injected = true;
        }
        if matches!(status[0], 5 | 6) {
            terminal = true;
            break;
        }
        if status[0] == 4 {
            break;
        }
    }
    assert!(
        injected,
        "playback never became active for stuck DMA injection"
    );
    assert!(
        terminal,
        "stuck DMA did not reach fault/quarantine: {status:?}"
    );
    eprintln!(
        "stuck DMA terminal {status:?}, host frames {}, events {}",
        capture.pcm.len() / 2,
        nano.codec_events().len()
    );
    assert_eq!(
        status[0], 6,
        "stuck DMA must quarantine ownership: {status:?}"
    );
    assert_eq!(status[4], 24);
    assert_ne!(status[9], 0, "quarantine did not retain cleanup detail");
    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xac)
        .expect("missing verified unmute write");
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xab)
        .map(|(index, _)| index)
        .expect("transport fault did not attempt mute");
    assert_eq!(
        events[mute].host_frames,
        (capture.pcm.len() / 2) as u64,
        "host audio leaked after fault mute"
    );
    assert_eq!(nano.live_ntc1(seq, Some(1)).unwrap(), (2, 1));
    assert_eq!(nano.live_ntc1(seq + 1, None).unwrap(), (2, 0));
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF in NANO_RX and a release build"]
fn linked_mode2_44k1_direct_and_88k2_irq_rates() {
    let elf = player_elf();
    for (name, data, frames, rate) in [
        ("AUDIBLE.flac", AUDIBLE44_FLAC, 6_000usize, 44_100u32),
        ("AUDIBLE.flac", AUDIBLE88_FLAC, 12_000usize, 88_200u32),
    ] {
        let (expected_host, expected_wire) = expected_high_rate(frames);
        let mut nano = boot_live(&elf, vec![(name.into(), data.to_vec())]);
        let mut seq = 900;
        select_track(&mut nano, seq, 5_000_000);
        seq += 10;
        assert_eq!(nano.live_ntc1(seq, Some(2)).unwrap(), (2, 0));
        seq += 1;
        nano.clear_codec_events();
        nano.set_host_muted(false);
        let mut capture = HostCapture::new();
        live_input(&mut nano, seq, Event::Play);
        seq += 1;
        let status = wait_terminal(&mut nano, &mut capture, &mut seq, 240);
        eprintln!(
            "{rate} Hz mode2 terminal {status:?}, host frames {}, rates {:?}, ended {}",
            capture.pcm.len() / 2,
            capture.rates,
            capture.ended
        );
        assert_eq!(status[0], 4, "{rate} Hz playback failed: {status:?}");
        assert_eq!(status[1], rate);
        assert_eq!(status[2], frames as u32);
        assert_eq!(status[4], 0);
        assert_eq!(capture.rates, vec![rate]);
        assert_eq!(capture.ended, 1);
        assert!(
            capture.wire.len() as u32 >= frames as u32 * 2,
            "{rate} Hz wire too short"
        );
        let host_start = capture
            .pcm
            .windows(expected_host.len())
            .position(|window| window == expected_host.as_slice())
            .unwrap_or_else(|| panic!("{rate} Hz host PCM mismatch"));
        assert!(capture.pcm[..host_start].iter().all(|&sample| sample == 0));
        assert!(
            capture.pcm[host_start + expected_host.len()..]
                .iter()
                .all(|&sample| sample == 0)
        );
        let wire_start = capture
            .wire
            .windows(expected_wire.len())
            .position(|window| window == expected_wire.as_slice())
            .unwrap_or_else(|| panic!("{rate} Hz wire PCM mismatch"));
        assert!(capture.wire[..wire_start].iter().all(|&word| word == 0));
        assert!(
            capture.wire[wire_start + expected_wire.len()..]
                .iter()
                .all(|&word| word == 0)
        );
        // The high-rate profile is the IRQ path, which reports IRQ timing
        // telemetry; the 44.1 kHz profile uses direct DMA.
        let events = nano.codec_events();
        assert!(
            events
                .iter()
                .any(|event| event.register == 0x090003 && event.value == 0xac)
        );
        if rate == 88_200 {
            assert_ne!(status[7], 0);
        } else {
            assert_eq!(status[7], 0);
        }
        assert_eq!(nano.live_ntc1(seq, Some(1)).unwrap(), (1, 0));
    }
}
