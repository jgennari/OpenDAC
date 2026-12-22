//! Linked Virtual Nano boot proof, damaged-OLED and Tools lifecycle checks.
use opendac::device_protocol::{Command, FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY, Reply, Report};
use opendac::ui::Event;
use opendac_sim::nano::Nano;

#[path = "common/live_tools.rs"]
mod live_tools;

fn player_elf() -> Vec<u8> {
    let path = opendac_xtask::player::test_image();
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

/// Return the single file-backed RX load offset and length of the ARM ELF.
fn load_segment(elf: &[u8]) -> (usize, usize) {
    assert_eq!(&elf[..4], b"\x7fELF");
    let phoff = u32_at(elf, 28) as usize;
    let phentsize = u16_at(elf, 42) as usize;
    let phnum = u16_at(elf, 44) as usize;
    let mut found = None;
    for index in 0..phnum {
        let ph = &elf[phoff + index * phentsize..];
        if u32_at(ph, 0) == 1 {
            assert!(found.is_none(), "expected one PT_LOAD");
            found = Some((u32_at(ph, 4) as usize, u32_at(ph, 16) as usize));
        }
    }
    found.expect("missing PT_LOAD")
}

fn rx_payload(elf: &[u8]) -> Vec<u8> {
    let (offset, size) = load_segment(elf);
    elf[offset..offset + size].to_vec()
}

fn fnv_bytes(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

fn boot(elf: &[u8]) -> Nano {
    let mut nano = Nano::load(elf).unwrap();
    nano.device_enumerate().unwrap();
    nano.run(16_000_000).unwrap();
    nano.drain();
    nano.drain_wire();
    nano.drain_host();
    nano
}

fn request(opcode: u8, seq: u16, payload: u8) -> Report {
    let mut report = [0; 64];
    report[0] = 1;
    report[1] = opcode;
    report[2..4].copy_from_slice(&seq.to_le_bytes());
    report[4] = payload;
    report
}

fn device_input(nano: &mut Nano, seq: u16, event: Event) {
    assert_eq!(
        nano.device_command(seq, Command::Input(event)).unwrap(),
        Reply::Ack
    );
}

fn proof(nano: &mut Nano, seq: u16) -> Report {
    nano.device_exchange(&request(0x0c, seq, 0)).unwrap()
}

fn expected_proof(elf: &[u8]) -> (u32, u32, u32) {
    let rx = rx_payload(elf);
    let digest = fnv_bytes(&rx[rx.len() - 4096..]);
    assert_eq!(digest, 0x8db6_112e, "high page checksum");
    let entry = 0x0305_0000 + rx.len() as u32 - 8;
    let leaf = digest.swap_bytes() ^ entry;
    let ram = (0..4096u32).fold(0x811c_9dc5u32, |hash, word| {
        (hash ^ (leaf ^ word)).wrapping_mul(0x0100_0193)
    });
    (digest, leaf, ram)
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_boot_proof_and_device_request_guards() {
    let elf = player_elf();
    let (digest, leaf, ram) = expected_proof(&elf);
    let mut nano = boot(&elf);
    let reply = proof(&mut nano, 0x24);
    assert_eq!(reply[0], 1);
    assert_eq!(reply[1], 0x8c);
    assert_eq!(&reply[2..4], &0x24u16.to_le_bytes());
    assert_eq!(&reply[4..8], b"RX64");
    assert_eq!(u32_at(&reply, 8), digest);
    assert_eq!(u32_at(&reply, 12), leaf);
    assert_eq!(u32_at(&reply, 16), ram);
    assert!(reply[20..].iter().all(|&byte| byte == 0));

    let diag = nano.device_diagnostics(0x25).unwrap();
    assert_ne!(diag.flags & FLAG_OLED_HEALTHY, 0);
    assert_ne!(diag.flags & FLAG_AUDIO_AVAILABLE, 0);
    assert_eq!(diag.dac_id, Some([0x43, 0x13, 0x10]));

    // Malformed input, page and proof requests return error reports and do
    // not mutate the frame or accept an input.
    for (seq, opcode, payload) in [(0x26u16, 2u8, 0xffu8), (0x27, 3, 0x10), (0x28, 12, 0x01)] {
        let response = nano
            .device_exchange(&request(opcode, seq, payload))
            .unwrap();
        assert_eq!(response[0], 1, "malformed opcode {opcode}");
        assert_eq!(response[1], 0xff, "malformed opcode {opcode}");
        assert_eq!(&response[2..4], &seq.to_le_bytes());
        assert!(response[4..].iter().all(|&byte| byte == 0));
    }
    let after = nano.device_diagnostics(0x29).unwrap();
    assert_eq!(after.revision, diag.revision);
    assert_eq!(after.inputs, diag.inputs);
    assert_eq!(after.flags, diag.flags);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_damaged_oled_boot_rejects_audio_and_keeps_controls() {
    let elf = player_elf();
    let (offset, size) = load_segment(&elf);
    let mut damaged = elf.clone();
    damaged[offset + size - 1] ^= 1;
    let mut raw = Nano::load(&damaged).unwrap();
    raw.set_oled_acknowledge(false);
    raw.device_enumerate().unwrap();
    raw.run(16_000_000).unwrap();
    raw.drain();
    raw.drain_wire();
    raw.drain_host();
    let mut nano = raw;

    let reply = proof(&mut nano, 0x31);
    assert_eq!(reply[1], 0x8c);
    assert_eq!(&reply[4..8], b"RX64");
    assert_ne!(u32_at(&reply, 8), 0x8db6_112e);
    assert_eq!(u32_at(&reply, 12), 0);
    assert_eq!(u32_at(&reply, 16), 0);

    let diag = nano.device_diagnostics(0x32).unwrap();
    assert_eq!(diag.flags & (FLAG_OLED_HEALTHY | FLAG_AUDIO_AVAILABLE), 0);
    assert!(diag.uptime_ms > 0);
    assert!(
        nano.frame().iter().all(|&byte| byte == 0),
        "OLED traffic continued after the address was not acknowledged"
    );

    // Controls still navigate to Tools -> Sine Tone, while Play is refused.
    nano.clear_codec_events();
    nano.drain_wire();
    for (step, event) in [Event::Rotate(1), Event::Select, Event::Select]
        .into_iter()
        .enumerate()
    {
        device_input(&mut nano, 0x40 + step as u16, event);
        nano.run(500_000).unwrap();
    }
    let before = nano.device_diagnostics(0x44).unwrap();
    device_input(&mut nano, 0x45, Event::Play);
    nano.run(8_000_000).unwrap();
    assert!(nano.drain_wire().iter().all(|&word| word == 0));
    assert!(
        nano.codec_events()
            .iter()
            .all(|event| !(event.register == 0x090003 && event.value & 7 == 4)),
        "damaged boot unmuted the codec"
    );
    let after = nano.device_diagnostics(0x46).unwrap();
    assert_eq!(after.inputs, before.inputs.wrapping_add(1));
    assert_eq!(after.flags & (FLAG_OLED_HEALTHY | FLAG_AUDIO_AVAILABLE), 0);
}

fn codec_shutdown_events(nano: &Nano) -> (usize, usize, usize, usize) {
    let events = nano.codec_events();
    let unmute = events
        .iter()
        .rposition(|event| event.register == 0x090003 && event.value == 0xec)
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
    (unmute, mute, hp_down, asp_down)
}

fn await_silence(nano: &mut Nano, context: &str) {
    let mut idle = 0;
    for _ in 0..400 {
        nano.run(500_000).unwrap();
        let pcm = nano.drain_wire();
        let powered_down = nano
            .codec_events()
            .iter()
            .any(|event| event.register == 0x020000 && event.value == 0xf6);
        if powered_down
            && pcm.iter().all(|&word| word == 0)
            && !nano.codec_unmuted()
            && nano
                .codec_events()
                .iter()
                .any(|event| event.register == 0x020000 && event.value == 0xfe)
        {
            idle += 1;
            if idle == 10 {
                return;
            }
        } else {
            idle = 0;
        }
    }
    panic!("{context}: codec/TX did not retire silently");
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_tools_timed_stop_restart_and_fault_lockout() {
    let elf = player_elf();
    let mut nano = boot(&elf);
    let mut seq = 0x51;
    for event in [Event::Rotate(1), Event::Select, Event::Select] {
        device_input(&mut nano, seq, event);
        seq += 1;
        nano.run(500_000).unwrap();
    }
    nano.run(1_000_000).unwrap();
    nano.drain_wire();

    // The default codec model leaves PDN_DONE low, so Tools exercises the
    // timed shutdown guards. Start, stop, inspect the transcript, then
    // restart on the same boot.
    for pass in ["first", "same-boot restart"] {
        nano.clear_codec_events();
        nano.drain_wire();
        device_input(&mut nano, seq, Event::Play);
        seq += 1;
        let mut started = false;
        for _ in 0..120 {
            nano.run(250_000).unwrap();
            if nano.drain_wire().iter().any(|&word| word != 0) && nano.codec_unmuted() {
                started = true;
                break;
            }
        }
        assert!(started, "{pass}: Tools did not reach active PCM");
        assert!(nano.codec_unmuted());
        if pass == "first" {
            device_input(&mut nano, seq, Event::Back);
            seq += 1;
        } else {
            nano.input(Event::Back);
        }
        await_silence(&mut nano, pass);
        let _ = codec_shutdown_events(&nano);
        let events = nano.codec_events();
        let last_power = events
            .iter()
            .rfind(|event| event.register == 0x020000)
            .expect("missing final power write");
        assert_eq!(last_power.value, 0xfe, "{pass}: rail release missing");
        assert!(
            events
                .iter()
                .any(|event| event.register == 0x080046 && event.value == 0x20),
            "{pass}: receiver cleanup did not release HP_STOP"
        );
    }

    // A failed unmute retires silently and locks out later Play requests
    // until the firmware restarts; clearing the emulator fault is not enough.
    nano.set_unmute_readback_fault(true);
    nano.clear_codec_events();
    nano.drain_wire();
    device_input(&mut nano, seq, Event::Play);
    seq += 1;
    // Observe the entire failed start, including the attempted unmute and
    // emergency mute. The codec is also muted during normal priming.
    let mut attempted = false;
    for _ in 0..200 {
        nano.run(250_000).unwrap();
        assert!(
            nano.drain_wire().iter().all(|&word| word == 0),
            "failed unmute admitted PCM"
        );
        let events = nano.codec_events();
        if let Some(unmute) = events
            .iter()
            .position(|event| event.register == 0x090003 && event.value == 0xec)
            && events[unmute + 1..]
                .iter()
                .any(|event| event.register == 0x090003 && event.value & 3 == 3)
            && !nano.codec_unmuted()
        {
            attempted = true;
            break;
        }
    }
    assert!(attempted, "unmute readback fault did not retire to mute");
    nano.run(8_000_000).unwrap();
    assert!(nano.drain_wire().iter().all(|&word| word == 0));
    let diag = nano.device_diagnostics(seq).unwrap();
    seq += 1;
    assert_eq!(
        diag.flags & FLAG_AUDIO_AVAILABLE,
        0,
        "failed Tools start did not clear audio availability"
    );
    nano.set_unmute_readback_fault(false);
    nano.clear_codec_events();
    device_input(&mut nano, seq, Event::Play);
    seq += 1;
    nano.run(8_000_000).unwrap();
    assert!(
        nano.drain_wire().iter().all(|&word| word == 0),
        "locked-out Tools accepted another Play"
    );
    assert!(
        nano.codec_events()
            .iter()
            .all(|event| !(event.register == 0x090003 && event.value & 7 == 4)),
        "locked-out Tools attempted to unmute"
    );
    let _ = seq;
}
