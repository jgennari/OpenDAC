//! Linked audible playback and EP0 USB control for the dual-core Nano model.
use opendac::device_protocol::{Command, FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY, Reply};
use opendac::ui::Event;
use opendac_sim::nano::{CodecEvent, HostAudio, Nano};

#[path = "common/replay.rs"]
mod replay;

fn player_elf() -> Vec<u8> {
    let path = opendac_xtask::player::test_image();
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

fn boot_device(elf: &[u8], media: Vec<(String, Vec<u8>)>) -> Nano {
    let mut nano = Nano::load(elf).unwrap();
    if !media.is_empty() {
        nano.mount(media).unwrap();
    }
    nano.device_enumerate().unwrap();
    nano.run(16_000_000).unwrap();
    nano.drain();
    nano.drain_wire();
    nano.drain_host();
    nano
}

fn device_input(nano: &mut Nano, seq: u16, event: Event) {
    assert_eq!(
        nano.device_command(seq, Command::Input(event)).unwrap(),
        Reply::Ack
    );
}

fn select_track(nano: &mut Nano, seq_base: u16, instructions_per_step: u32) {
    for step in 0..2 {
        device_input(nano, seq_base + step, Event::Select);
        nano.run(instructions_per_step).unwrap();
        nano.drain();
        nano.drain_wire();
        nano.drain_host();
    }
}

fn wav_source(frames: usize) -> Vec<[i16; 2]> {
    (0..frames)
        .map(|frame| {
            if frame % 240 < 120 {
                [2048, -1024]
            } else {
                [-2048, 1024]
            }
        })
        .collect()
}

fn wav_fixture(frames: usize) -> (Vec<u8>, Vec<[i16; 2]>) {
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
    let source = wav_source(frames);
    for [left, right] in &source {
        wav.extend(left.to_le_bytes());
        wav.extend(right.to_le_bytes());
    }
    (wav, source)
}

fn attenuation_gain(code: u8) -> i32 {
    if code >= 0xfe {
        0
    } else {
        (32768.0 * 10f64.powf(-f64::from(code) / 40.0)).round() as i32
    }
}

fn apply_gain(sample: i16, gain: i32) -> i16 {
    ((i32::from(sample) * gain + 0x4000) >> 15).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
        as i16
}

fn unmute_code(value: u8) -> bool {
    value & 0x03 == 0 && value & 0x04 != 0
}

/// Reconstruct the admitted host stream from the codec writes recorded during
/// playback and the independent source PCM. Each captured frame uses the
/// attenuation and mute state in effect at that frame.
fn expected_host_pcm(source: &[[i16; 2]], events: &[CodecEvent], captured: &[i16]) -> Vec<i16> {
    assert!(captured.len().is_multiple_of(2));
    let total = captured.len() / 2;
    let start = captured
        .chunks_exact(2)
        .position(|pair| pair != [0, 0])
        .expect("no audible stereo source PCM");
    assert!(start + source.len() <= total, "short audible source");
    let mut volume_a = 0x78u8;
    let mut volume_b = 0x78u8;
    let mut mute = 0xa8u8;
    let mut power = 0xfeu8;
    let mut event = 0usize;
    let baseline = events
        .iter()
        .map(|entry| entry.host_frames)
        .min()
        .unwrap_or(0);
    let mut gains = Vec::with_capacity(total);
    for frame in 0..total {
        while event < events.len()
            && events[event].host_frames.saturating_sub(baseline) <= frame as u64
        {
            let entry = events[event];
            match entry.register {
                0x090001 => volume_b = entry.value,
                0x090002 => volume_a = entry.value,
                0x090003 => mute = entry.value,
                0x020000 => power = entry.value,
                _ => {}
            }
            event += 1;
        }
        let admitted = unmute_code(mute) && power & 0x50 == 0;
        let left = attenuation_gain(volume_a);
        let right = if mute & 0x40 != 0 {
            left
        } else {
            attenuation_gain(volume_b)
        };
        gains.push(if admitted { [left, right] } else { [0, 0] });
    }
    let mut expected = Vec::with_capacity(captured.len());
    for (index, gain) in gains.into_iter().enumerate() {
        let pair = index
            .checked_sub(start)
            .and_then(|source_index| source.get(source_index))
            .map_or([0, 0], |frame| {
                [apply_gain(frame[0], gain[0]), apply_gain(frame[1], gain[1])]
            });
        expected.extend(pair);
    }
    expected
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

fn expected_high_rate(frames: usize) -> (Vec<[i16; 2]>, Vec<u32>) {
    let pcm = (0..frames).map(|frame| {
        if frame % 240 < 120 {
            [1_000_000i32, -500_000i32]
        } else {
            [-1_000_000i32, 500_000i32]
        }
    });
    let source = pcm
        .clone()
        .map(|pair| pair.map(|sample| (sample >> 8) as i16))
        .collect();
    let wire = pcm
        .flat_map(|pair| pair.map(|sample| (sample << 8) as u32))
        .collect();
    (source, wire)
}

fn verify_source_wire(wire: &[u32], expected: &[u32], name: &str) {
    let start = wire.iter().position(|&word| word != 0).expect(name) & !1;
    let end = start + expected.len();
    assert!(wire.len() >= end + 960, "{name}: missing silent tail");
    assert!(wire[..start].iter().all(|&word| word == 0));
    for (index, (actual, expected)) in wire[start..end].iter().zip(expected).enumerate() {
        assert_eq!(actual, expected, "{name}: wire slot {index}");
    }
    assert!(
        wire[end..].iter().all(|&word| word == 0),
        "{name}: post-source signal"
    );
}

fn wait_terminal(
    nano: &mut Nano,
    capture: &mut HostCapture,
    seq: &mut u16,
    max: usize,
) -> [u32; 14] {
    for _ in 0..max {
        capture.advance(nano, 500_000);
        let status = nano.device_ntv1(*seq).unwrap();
        capture.drain(nano);
        *seq = seq.wrapping_add(1);
        if matches!(status[0], 4..=6) {
            return status;
        }
    }
    panic!("native playback did not reach a terminal phase");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn device_ep0_enumerates_and_ntc1_modes_round_trip() {
    let elf = player_elf();
    let mut nano = Nano::load(&elf).unwrap();
    nano.device_enumerate().unwrap();
    // Boot first puts the codec in its safe reset state. Observe later requests.
    nano.clear_codec_events();
    let assert_idle = |nano: &mut Nano, seq| {
        assert_eq!(nano.device_ntc1(seq, None).unwrap(), (2, 0));
        assert_eq!(nano.device_ntv1(seq + 1).unwrap(), [0; 14]);
        let probe = nano.playback_probe();
        assert!(probe.psp_selected && probe.stack_floors_intact);
        assert!(!probe.tx && probe.dma_arms == 0 && !probe.codec_awake && !probe.headphone_rail);
        assert!(
            nano.codec_events().is_empty(),
            "idle request wrote the codec"
        );
    };
    assert_idle(&mut nano, 1);
    nano.device_enumerate().unwrap();
    assert_idle(&mut nano, 3);
    for (seq, route, status) in [(5, 2, 0), (8, 1, 1), (11, 0, 1)] {
        assert_eq!(nano.device_ntc1(seq, Some(route)).unwrap(), (2, status));
        assert_idle(&mut nano, seq + 1);
    }
    nano.run(24_000_000).unwrap();
    nano.drain();
    let diag = nano.device_diagnostics(20).unwrap();
    assert_ne!(diag.flags & FLAG_OLED_HEALTHY, 0);
    assert_ne!(diag.flags & FLAG_AUDIO_AVAILABLE, 0);
    // USB control input events round-trip through the control endpoint.
    let before = nano.device_diagnostics(21).unwrap();
    device_input(&mut nano, 22, Event::Rotate(1));
    nano.run(200_000).unwrap();
    let after = nano.device_diagnostics(23).unwrap();
    assert_eq!(after.inputs, before.inputs.wrapping_add(1));
    assert_ne!(after.revision, before.revision);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_mode2_wav_direct_playback_restart_and_guards() {
    let elf = player_elf();
    let frames = 9_617;
    let (wav, source) = wav_fixture(frames);
    let mut nano = boot_device(&elf, vec![("TEST.wav".into(), wav)]);
    let mut seq = 100;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.device_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    let wire_base = nano.wire_words();
    let mut capture = HostCapture::new();
    device_input(&mut nano, seq, Event::Play);
    seq += 1;
    // Busy mode changes are rejected while playback is active.
    let mut saw_busy = false;
    let mut status;
    for _ in 0..80 {
        capture.advance(&mut nano, 200_000);
        status = nano.device_ntv1(seq).unwrap();
        capture.drain(&mut nano);
        seq += 1;
        if status[0] == 2 {
            assert_eq!(nano.device_ntc1(seq, Some(1)).unwrap(), (2, 1));
            seq += 1;
            assert_eq!(nano.device_ntc1(seq, Some(0)).unwrap(), (2, 1));
            seq += 1;
            assert_eq!(nano.device_ntc1(seq, None).unwrap(), (2, 0));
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
    assert_eq!(status[3], frames as u32);
    assert_eq!(status[4], 0);
    assert_ne!(
        status[13] & (1 << 31),
        0,
        "timed HP shutdown was not reported"
    );
    assert_eq!(capture.rates, vec![48_000]);
    assert_eq!(capture.ended, 1);
    assert!(!nano.codec_unmuted());

    // The host hears only codec-admitted PCM with the active codec gain.
    let expected = expected_host_pcm(&source, nano.codec_events(), &capture.pcm);
    assert_eq!(
        capture.pcm, expected,
        "admitted host PCM differs from the codec-gated WAV"
    );
    let expected_wire: Vec<_> = source
        .iter()
        .flatten()
        .map(|&sample| (i32::from(sample) << 16) as u32)
        .collect();
    verify_source_wire(&capture.wire, &expected_wire, "WAV EOF");

    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xec)
        .expect("missing verified unmute write");
    assert_eq!(
        events[unmute].host_frames, 0,
        "PCM admitted before verified unmute"
    );
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xef)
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
    device_input(&mut nano, seq, Event::Play);
    seq += 1;
    let mut status = [0u32; 14];
    let mut started = false;
    for _ in 0..120 {
        second.advance(&mut nano, 200_000);
        status = nano.device_ntv1(seq).unwrap();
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
    let expected = expected_host_pcm(&source, nano.codec_events(), &second.pcm);
    assert_eq!(
        second.pcm, expected,
        "restart did not replay gated source PCM"
    );
    assert_eq!(second.rates, vec![48_000]);
    assert_eq!(second.ended, 1);
    verify_source_wire(&second.wire, &expected_wire, "WAV restart");
    assert_eq!(status[2], frames as u32);
    assert_eq!(nano.device_ntc1(seq, Some(1)).unwrap(), (2, 1));
    seq += 1;
    assert_eq!(nano.device_ntc1(seq, None).unwrap(), (2, 0));
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_mode2_high_rate_96k_irq_matches_reference() {
    let elf = player_elf();
    let frames = 19_200usize;
    let (source, expected_wire) = expected_high_rate(frames);
    let mut nano = boot_device(&elf, vec![("AUDIBLE.flac".into(), AUDIBLE96_FLAC.to_vec())]);
    let mut seq = 300;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.device_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    let mut capture = HostCapture::new();
    device_input(&mut nano, seq, Event::Play);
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
    assert_ne!(
        status[13] & (1 << 31),
        0,
        "timed HP shutdown was not reported"
    );
    assert_eq!(capture.rates, vec![96_000]);
    assert_eq!(capture.ended, 1);

    let expected_host = expected_host_pcm(&source, nano.codec_events(), &capture.pcm);
    assert_eq!(
        capture.pcm, expected_host,
        "admitted 96 kHz host PCM differs from the codec-gated reference"
    );
    verify_source_wire(&capture.wire, &expected_wire, "96 kHz FLAC");
    assert_ne!(status[7], 0, "missing linked IRQ timing telemetry");
    assert_eq!((status[6], status[9]), (0, 0), "unclean IRQ retirement");

    // The linked IRQ session still follows the codec guard sequence.
    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xec)
        .expect("missing verified unmute write");
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xef)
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
    assert_eq!(nano.device_ntc1(seq, Some(1)).unwrap(), (2, 1));
    seq += 1;
    assert_eq!(nano.device_ntc1(seq, None).unwrap(), (2, 0));
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_mode2_unmute_readback_fault_retires_silent() {
    let elf = player_elf();
    let (wav, _) = wav_fixture(9_617);
    verify_unmute_fault(&elf, "TEST.wav", wav, 48_000, 9_617);
    verify_unmute_fault(
        &elf,
        "AUDIBLE.flac",
        AUDIBLE96_FLAC.to_vec(),
        96_000,
        19_200,
    );
    verify_unmute_fault(
        &elf,
        "PINNED.flac",
        replay::PINNED_FLAC.to_vec(),
        96_000,
        replay::PINNED_FRAMES,
    );
}

fn verify_unmute_fault(elf: &[u8], name: &str, data: Vec<u8>, rate: u32, frames: u32) {
    let mut nano = boot_device(elf, vec![(name.into(), data)]);
    let mut seq = 500;
    select_track(&mut nano, seq, 5_000_000);
    let track = *nano.frame();
    seq += 10;
    assert_eq!(nano.device_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    nano.set_unmute_readback_fault(true);
    let idle_route = nano.playback_probe().route;
    let wire_base = nano.wire_words();
    let mut capture = HostCapture::new();
    device_input(&mut nano, seq, Event::Play);
    seq += 1;
    let status = wait_terminal(&mut nano, &mut capture, &mut seq, 160);
    eprintln!(
        "{name} unmute fault terminal {status:?}, host frames {}, events {}",
        capture.pcm.len() / 2,
        nano.codec_events().len()
    );
    assert_eq!(&status[..5], &[5, rate, 0, frames, 67]);
    assert_eq!((status[6], status[9], status[12]), (0, 0, 0));
    assert_eq!(
        status[13] >> 16,
        0x4643,
        "unmute readback update diagnostic"
    );
    assert_ne!(status[13] & 0xffff, 0);
    assert!(capture.pcm.is_empty(), "failed unmute admitted host audio");
    replay::assert_shutdown(nano.codec_events(), &capture.wire, wire_base, true);
    replay::assert_retired(&mut nano, idle_route);
    nano.set_unmute_readback_fault(false);

    nano.run(5_000_000).unwrap();
    let failed = *nano.frame();
    assert_ne!(failed, track, "unmute fault did not display a failure");
    nano.input(Event::Select);
    nano.run(5_000_000).unwrap();
    assert_eq!(*nano.frame(), failed, "wheel click dismissed the failure");
    nano.input(Event::Back);
    assert!(
        (0..36).any(|_| {
            nano.run(1_000_000).unwrap();
            nano.frame() == &track
        }),
        "wheel hold did not dismiss the failure and restore the track row"
    );
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_mode2_stuck_dma_quarantines_and_mutes() {
    let elf = player_elf();
    verify_stuck_dma(&elf, "AUDIBLE.flac", AUDIBLE96_FLAC, 19_200);
    verify_stuck_dma(
        &elf,
        "PINNED.flac",
        replay::PINNED_FLAC,
        replay::PINNED_FRAMES,
    );
}

fn verify_stuck_dma(elf: &[u8], name: &str, data: &[u8], frames: u32) {
    let mut nano = boot_device(elf, vec![(name.into(), data.to_vec())]);
    let mut seq = 700;
    select_track(&mut nano, seq, 5_000_000);
    seq += 10;
    assert_eq!(nano.device_ntc1(seq, Some(2)).unwrap(), (2, 0));
    seq += 1;
    nano.clear_codec_events();
    nano.set_host_muted(false);
    let mut capture = HostCapture::new();
    device_input(&mut nano, seq, Event::Play);
    seq += 1;
    let mut injected = false;
    let mut status = [0u32; 14];
    let mut terminal = false;
    for _ in 0..240 {
        capture.advance(&mut nano, 250_000);
        status = nano.device_ntv1(seq).unwrap();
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
        "{name} stuck DMA terminal {status:?}, host frames {}, events {}",
        capture.pcm.len() / 2,
        nano.codec_events().len()
    );
    assert_eq!(
        status[0], 6,
        "stuck DMA must quarantine ownership: {status:?}"
    );
    assert_eq!(status[4], 24);
    assert_eq!((status[1], status[3]), (96_000, frames));
    assert!(status[2] < frames);
    assert_ne!(status[9], 0, "quarantine did not retain cleanup detail");
    let probe = nano.playback_probe();
    let (stuck_at, arms) = probe
        .stuck_at
        .expect("modeled DMA never stopped progressing");
    assert!(probe.irq_closed && probe.tx && probe.dma_channels == 1 << 5);
    assert!(probe.stack_floors_intact);
    assert_eq!(
        probe.dma_arms, arms,
        "DMA rearmed after losing ownership witness"
    );
    let events = nano.codec_events();
    let unmute = events
        .iter()
        .position(|event| event.register == 0x090003 && event.value == 0xec)
        .expect("missing verified unmute write");
    let mute = events
        .iter()
        .enumerate()
        .skip(unmute + 1)
        .find(|(_, event)| event.register == 0x090003 && event.value == 0xcf)
        .map(|(index, _)| index)
        .expect("transport fault did not attempt mute");
    assert!((1..20_000 * 48).contains(&(events[mute].cycles - stuck_at)));
    assert_eq!(
        events[mute].host_frames,
        (capture.pcm.len() / 2) as u64,
        "host audio leaked after fault mute"
    );
    assert_eq!(nano.device_ntc1(seq, Some(1)).unwrap(), (2, 1));
    assert_eq!(nano.device_ntc1(seq + 1, None).unwrap(), (2, 0));
    assert!(!nano.codec_unmuted());
    let mut retry = HostCapture::new();
    device_input(&mut nano, seq + 2, Event::Play);
    retry.advance(&mut nano, 10_000_000);
    let locked = nano.device_ntv1(seq + 3).unwrap();
    retry.drain(&mut nano);
    assert_eq!(
        &locked[..5],
        &status[..5],
        "Play escaped transport quarantine"
    );
    assert_eq!(locked[9], status[9]);
    assert!(
        retry.pcm.is_empty(),
        "Play admitted host audio after quarantine"
    );
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_mode2_44k1_direct_and_88k2_irq_rates() {
    let elf = player_elf();
    for (name, data, frames, rate) in [
        ("AUDIBLE.flac", AUDIBLE44_FLAC, 6_000usize, 44_100u32),
        ("AUDIBLE.flac", AUDIBLE88_FLAC, 12_000usize, 88_200u32),
    ] {
        let (source, expected_wire) = expected_high_rate(frames);
        let mut nano = boot_device(&elf, vec![(name.into(), data.to_vec())]);
        let mut seq = 900;
        select_track(&mut nano, seq, 5_000_000);
        seq += 10;
        assert_eq!(nano.device_ntc1(seq, Some(2)).unwrap(), (2, 0));
        seq += 1;
        nano.clear_codec_events();
        nano.set_host_muted(false);
        let mut capture = HostCapture::new();
        device_input(&mut nano, seq, Event::Play);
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
        let expected_host = expected_host_pcm(&source, nano.codec_events(), &capture.pcm);
        assert_eq!(
            capture.pcm, expected_host,
            "{rate} Hz host PCM differs from the codec-gated reference"
        );
        verify_source_wire(&capture.wire, &expected_wire, &format!("{rate} Hz FLAC"));
        assert_eq!(status[3], frames as u32);
        assert_eq!((status[6], status[9]), (0, 0), "unclean retirement");
        // The high-rate profile is the IRQ path, which reports IRQ timing
        // telemetry; the 44.1 kHz profile uses direct DMA.
        let events = nano.codec_events();
        assert!(
            events
                .iter()
                .any(|event| event.register == 0x090003 && event.value == 0xec)
        );
        if rate == 88_200 {
            assert_ne!(status[7], 0);
        } else {
            assert_eq!(status[7], 0);
        }
        assert_eq!(nano.device_ntc1(seq, Some(1)).unwrap(), (2, 1));
    }
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_music_tools_music_transition() {
    let elf = player_elf();
    let frames = 9_617;
    let (wav, source) = wav_fixture(frames);
    let mut nano = boot_device(&elf, vec![("TEST.wav".into(), wav)]);
    let home = *nano.frame();
    select_track(&mut nano, 1, 5_000_000);
    let track = *nano.frame();
    let mut seq = 3;
    let expected_wire: Vec<_> = source
        .iter()
        .flatten()
        .map(|&sample| (i32::from(sample) << 16) as u32)
        .collect();

    for pass in 0..2 {
        nano.clear_codec_events();
        let mut capture = HostCapture::new();
        device_input(&mut nano, seq, Event::Play);
        seq += 1;
        // Wait for PCM before looking up terminal status. The second start
        // may still report the previous EOF while the new source opens.
        for _ in 0..120 {
            capture.advance(&mut nano, 250_000);
            if capture.wire.iter().any(|&word| word != 0) {
                break;
            }
        }
        let status = wait_terminal(&mut nano, &mut capture, &mut seq, 120);
        assert_eq!(status[0], 4, "music pass {pass}: {status:?}");
        assert_eq!(status[1], 48_000);
        assert_eq!(status[3], frames as u32, "music pass {pass}: {status:?}");
        verify_source_wire(&capture.wire, &expected_wire, "music around Tools");
        assert!(!nano.codec_unmuted(), "music EOF left the codec unmuted");
        if pass == 1 {
            break;
        }

        // Track list -> Library -> Home.
        for _ in 0..2 {
            device_input(&mut nano, seq, Event::Back);
            seq += 1;
            nano.run(5_000_000).unwrap();
        }
        assert_eq!(*nano.frame(), home);
        for event in [Event::Rotate(1), Event::Select, Event::Play] {
            device_input(&mut nano, seq, event);
            seq += 1;
            nano.run(5_000_000).unwrap();
        }
        let mut tool = HostCapture::new();
        for _ in 0..120 {
            tool.advance(&mut nano, 250_000);
            if tool.pcm.iter().any(|&sample| sample != 0) {
                break;
            }
        }
        assert_eq!(tool.rates, [48_000]);
        assert!(tool.pcm.iter().any(|&sample| sample != 0));
        assert!(tool.pcm.chunks_exact(2).all(|pair| pair[0] == pair[1]));
        device_input(&mut nano, seq, Event::Back);
        seq += 1;
        tool.advance(&mut nano, 16_000_000);
        assert!(!nano.codec_unmuted(), "Tools Back left the codec unmuted");
        assert_eq!(tool.ended, 1);
        // The live editor may return to the focused tool or the list.
        let tools_home = *nano.frame();
        for _ in 0..2 {
            device_input(&mut nano, seq, Event::Back);
            seq += 1;
            nano.run(5_000_000).unwrap();
            if nano.frame()[..40] == home[..40] {
                break;
            }
        }
        assert_ne!(*nano.frame(), tools_home);
        device_input(&mut nano, seq, Event::Rotate(-1));
        seq += 1;
        nano.run(5_000_000).unwrap();
        assert_eq!(*nano.frame(), home);
        for _ in 0..2 {
            device_input(&mut nano, seq, Event::Select);
            seq += 1;
            nano.run(5_000_000).unwrap();
        }
        assert_eq!(*nano.frame(), track);
        assert!(nano.drain_wire().iter().all(|&word| word == 0));
        nano.drain_host();
    }
}
