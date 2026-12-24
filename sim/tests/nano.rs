//! Offline end-to-end check with the linked player. Never opens HID or an audio device.
use opendac::ui::Event;
use opendac_sim::nano::Nano;

fn fingerprint(nano: &Nano) -> u32 {
    nano.frame().iter().fold(0x811c9dc5_u32, |h, &byte| {
        (h ^ u32::from(byte)).wrapping_mul(0x01000193)
    })
}

fn advance(nano: &mut Nano, millions: u32) -> u32 {
    for _ in 0..millions {
        nano.run(1_000_000).unwrap();
        nano.drain();
    }
    fingerprint(nano)
}

fn player_image() -> Vec<u8> {
    let path = opendac_xtask::player::test_image();
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

#[test]
#[ignore = "requires scripts/player.sh virtual build and a release build for speed"]
fn linked_player() {
    let mut nano = Nano::load(&player_image()).unwrap();
    // Compare the linked OLED with the independent 128 × 32 study output.
    let home = advance(&mut nano, 24);
    let reference = include_bytes!("../../src/ui/display/reference/battery-home.mono");
    let frame = opendac::device_protocol::framebuffer(nano.frame());
    for y in 0..32 {
        for x in 0..128 {
            assert_eq!(
                frame.pixel(x, y),
                reference[16 * y + x / 8] & (128 >> (x % 8)) != 0,
                "Home at ({x},{y})"
            );
        }
    }
    nano.input(Event::Rotate(1));
    let tools = advance(&mut nano, 5);
    assert_ne!(home, tools);
    nano.input(Event::Select);
    assert_ne!(advance(&mut nano, 5), tools);
    nano.input(Event::Play);
    let mut peak = 0;
    for _ in 0..24 {
        nano.run(1_000_000).unwrap();
        for sample in nano.drain() {
            peak = peak.max(sample.unsigned_abs());
        }
    }
    assert_ne!(peak, 0, "no signal reached I2S");
}

#[test]
#[ignore = "requires the linked player and local codec fixtures"]
fn guest_decodes_virtual_sd() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let elf = player_image();
    for path in [
        "board/tests/fixtures/pulse.flac",
        "board/tests/fixtures/mp3-pulse.mp3",
    ] {
        let mut nano = Nano::load(&elf).unwrap();
        let ext = path.rsplit_once('.').unwrap().1;
        nano.mount(vec![(
            format!("track.{ext}"),
            std::fs::read(root.join(path)).unwrap(),
        )])
        .unwrap();
        advance(&mut nano, 16);
        // Player → Files → track. Discard the DAC's low-level startup sequence.
        for _ in 0..2 {
            nano.input(Event::Select);
            advance(&mut nano, 5);
        }
        let track = fingerprint(&nano);
        nano.input(Event::Play);
        let mut signal = 0;
        for _ in 0..60 {
            nano.run(1_000_000).unwrap();
            signal += nano
                .drain()
                .chunks_exact(2)
                .filter(|pair| pair.iter().any(|s| s.unsigned_abs() > 16))
                .count();
        }
        assert!(signal > 1000, "{path} produced only {signal} signal frames");
        assert_eq!(
            fingerprint(&nano),
            track,
            "{path} did not return to the track at EOF"
        );
    }
}

#[test]
#[ignore = "requires scripts/player.sh virtual build"]
fn linked_player_reports_irq_stacks_and_empty_legacy_pcm_counters() {
    use opendac::nano_layout::{PROCESS_STACK_BYTES, STACK_FLOOR, STACK_GUARD_WORDS, STACK_TOP};

    let mut nano = Nano::load(&player_image()).unwrap();
    nano.device_enumerate().unwrap();

    let mut request = [0; 64];
    request[..5].copy_from_slice(&[1, 0x11, 0x34, 0x12, 1]);
    let stacks = nano.device_exchange(&request).unwrap();
    assert_eq!(&stacks[..8], b"\x01\x91\x34\x12SD01");
    let msp = u32::from_le_bytes(stacks[56..60].try_into().unwrap());
    let psp = u32::from_le_bytes(stacks[60..64].try_into().unwrap());
    let guard_bytes = (STACK_GUARD_WORDS * size_of::<u32>()) as u32;
    assert!(msp <= STACK_TOP - STACK_FLOOR - guard_bytes);
    assert!((4..=PROCESS_STACK_BYTES - guard_bytes).contains(&psp));
    assert_eq!((msp | psp) & 3, 0);

    request[4] = 0;
    let sd = nano.device_exchange(&request).unwrap();
    assert_eq!(&sd[..8], &stacks[..8]);
    assert_eq!(&sd[44..60], &[0; 16]);

    request[1] = 0x12;
    let pcm = nano.device_exchange(&request).unwrap();
    assert_eq!(&pcm[..8], b"\x01\x92\x34\x12PCM1");
    assert_eq!(&pcm[8..], &[0; 56]);
}

fn usb_pcm(nano: &mut Nano, millis: u32, pcm: [i16; 2]) -> (u32, Vec<u32>) {
    let [left, right] = pcm.map(i16::to_le_bytes);
    let mut packet = [0; 192];
    for frame in packet.chunks_exact_mut(4) {
        frame.copy_from_slice(&[left[0], left[1], right[0], right[1]]);
    }
    let mut received = 0;
    for _ in 0..millis {
        received += u32::from(nano.usb_iso_out(&packet));
        nano.run(24_000).unwrap();
    }
    (received, nano.drain_wire())
}

// Check endpoint pacing independently of the FIFO, which can mask lost packets.
fn streaming_window(nano: &mut Nano, pcm: [i16; 2]) -> Vec<u32> {
    let (received, wire) = usb_pcm(nano, 160, pcm);
    assert_eq!(received, 160, "USB OUT missed a streaming frame");
    assert_eq!(wire.len(), 160 * 48 * 2);
    wire
}

fn usb_slots(pcm: [i16; 2], volume: u8) -> [u32; 2] {
    let gain = i32::from(volume) * 32768 / 100;
    pcm.map(|sample| ((i32::from(sample) * gain / 32768) << 14) as u32)
}

#[test]
#[ignore = "requires a freshly linked player ELF and a release build"]
fn linked_usb_dac_pcm_and_panel() {
    use opendac::{
        device_protocol::{Command, Reply, framebuffer},
        ui::{Framebuffer, Ui, UsbMode, UsbStatus},
    };

    let mut nano = Nano::load(&player_image()).unwrap();
    nano.device_enumerate().unwrap();
    let mut ui = Ui::nano();
    ui.set_battery(opendac::battery::Battery {
        level: Some(3), // Virtual Nano boots with 800 counts.
        ..Default::default()
    });
    ui.enable_music();
    ui.enable_usb();
    for (seq, event) in [
        Event::Rotate(-2),
        Event::Select,
        Event::Rotate(1),
        Event::Select,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            nano.device_command(seq as u16, Command::Input(event))
                .unwrap(),
            Reply::Ack
        );
        ui.nano_input(event);
    }
    advance(&mut nano, 18);
    nano.usb_enumerate_dac().unwrap();
    advance(&mut nano, 4);
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Connected);
    let mut expected = Framebuffer::default();
    ui.render(&mut expected);
    assert_eq!(framebuffer(nano.frame()), expected, "connected, waiting");

    let input = [-24_000, 6_000];
    nano.usb_control(1, 11, 1, 1, 0, None).unwrap();
    usb_pcm(&mut nano, 650, input);
    assert!(nano.codec_unmuted());
    let baseline = usb_slots(input, ui.music_volume());
    let wire = streaming_window(&mut nano, input);
    assert!(wire.chunks_exact(2).all(|pair| pair == baseline));
    ui.set_usb_dac_peaks(Some(input.map(i16::unsigned_abs)));
    ui.render(&mut expected);
    assert_eq!(
        framebuffer(nano.frame()),
        expected,
        "independent input peaks"
    );

    nano.input(Event::Rotate(-1));
    ui.nano_input(Event::Rotate(-1));
    let louder = usb_slots(input, ui.music_volume());
    assert_ne!(baseline, louder);
    let wire = streaming_window(&mut nano, input);
    let mut previous = baseline[1];
    let mut ramp_frames = 0;
    for (index, pair) in wire.chunks_exact(2).enumerate() {
        let left = pair[0] as i32 >> 14;
        let right = pair[1] as i32 >> 14;
        assert!(
            (-3..=0).contains(&(left + 4 * right)),
            "stereo slot mismatch"
        );
        assert!(
            (previous..=louder[1]).contains(&pair[1]),
            "nonmonotonic ramp at {index}: {} to {right}, expected max {}",
            previous >> 14,
            louder[1] >> 14
        );
        previous = pair[1];
        ramp_frames += usize::from((baseline[1] + 1..louder[1]).contains(&pair[1]));
    }
    assert!(
        ramp_frames > 300,
        "volume change did not ramp: {ramp_frames}"
    );
    assert_eq!(previous, louder[1]);
    ui.tick(160);
    ui.render(&mut expected);
    assert_eq!(
        framebuffer(nano.frame()),
        expected,
        "volume overlay must preserve input peaks"
    );

    nano.usb_control(1, 11, 0, 1, 0, None).unwrap();
    advance(&mut nano, 28);
    assert!(!nano.playback_probe().tx);
    assert!(!nano.codec_unmuted());
    ui.tick(1200);
    ui.set_usb_dac_peaks(None);
    ui.render(&mut expected);
    assert_eq!(
        framebuffer(nano.frame()),
        expected,
        "stopped stream cleared peaks"
    );

    // The opposite channel is dominant on restart, with no old peak hold.
    let swapped = [input[1], input[0]];
    nano.usb_control(1, 11, 1, 1, 0, None).unwrap();
    usb_pcm(&mut nano, 650, swapped);
    let wire = streaming_window(&mut nano, swapped);
    assert!(
        wire.chunks_exact(2)
            .all(|pair| pair == usb_slots(swapped, ui.music_volume()))
    );
    ui.set_usb_dac_peaks(Some(swapped.map(i16::unsigned_abs)));
    ui.render(&mut expected);
    assert_eq!(
        framebuffer(nano.frame()),
        expected,
        "restart with swapped input"
    );

    nano.usb_enumerate_dac().unwrap();
    advance(&mut nano, 28);
    assert!(!nano.playback_probe().tx);
    assert!(!nano.codec_unmuted());
    ui.set_usb_dac_peaks(None);
    ui.render(&mut expected);
    assert_eq!(
        framebuffer(nano.frame()),
        expected,
        "bus reset cleared peaks"
    );

    nano.usb_control(1, 11, 1, 1, 0, None).unwrap();
    usb_pcm(&mut nano, 650, input);
    assert!(nano.codec_unmuted());
    // With the streaming alternate still selected, stop sending packets.
    advance(&mut nano, 28);
    assert!(!nano.codec_unmuted());
    assert!(!nano.playback_probe().tx);
    ui.set_usb_dac_error(opendac::ui::UsbDacError {
        code: Some(90),
        retry: true,
        cause: None,
    });
    ui.render(&mut expected);
    assert_eq!(framebuffer(nano.frame()), expected, "packet timeout");
    nano.input(Event::Select);
    advance(&mut nano, 12);
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Connected);
    ui.render(&mut expected);
    assert_eq!(framebuffer(nano.frame()), expected, "retry waits for PCM");
    usb_pcm(&mut nano, 650, input);
    assert!(nano.codec_unmuted());
    assert!(
        streaming_window(&mut nano, input)
            .chunks_exact(2)
            .all(|pair| pair == usb_slots(input, ui.music_volume()))
    );
    nano.input(Event::Back);
    usb_pcm(&mut nano, 1_200, input);
    assert!(!nano.playback_probe().tx);
    nano.device_enumerate().unwrap();
    assert!(matches!(
        nano.device_command(7, Command::Status).unwrap(),
        Reply::Status { .. }
    ));
}
