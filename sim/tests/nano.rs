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
    let reference = include_bytes!("../../src/ui/display/reference/player.mono");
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
        // Player → Folders → track. Discard the DAC's low-level startup sequence.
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
