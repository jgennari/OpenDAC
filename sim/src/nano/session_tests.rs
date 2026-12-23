use super::*;
use opendac::{
    device_protocol::{Command, Reply},
    nano_layout::{CRASH_BASE, CRASH_SESSION_OFFSET},
    ui::Event,
};
const CRU_BASE: u32 = 0x4018_0000;

fn owner(nano: &mut Nano) -> u32 {
    nano.board
        .read(CRASH_BASE + CRASH_SESSION_OFFSET, 4)
        .unwrap()
}

fn control_input(nano: &mut Nano, seq: &mut u16, event: Event) {
    assert_eq!(
        nano.device_command(*seq, Command::Input(event)).unwrap(),
        Reply::Ack
    );
    *seq += 1;
    nano.run(4_000_000).unwrap();
}

fn sd_retired(nano: &mut Nano) {
    assert_ne!(nano.board.read(CRU_BASE + 0xc4, 4).unwrap() & 2, 0);
    assert_ne!(nano.board.read(CRU_BASE + 0x84, 4).unwrap() & 0x100, 0);
}

fn music_usb_file_usb_dac_music_handoff(
    nano: &mut Nano,
    mut checkpoint: impl FnMut(&mut Nano, &str),
) {
    nano.mount(vec![(
        "TRACK.flac".into(),
        include_bytes!("testdata/replay-96000-24.flac").to_vec(),
    )])
    .unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    checkpoint(nano, "mounted Music menu");
    let mut seq = 1;
    control_input(nano, &mut seq, Event::Select);
    assert_eq!(owner(nano), 2);
    checkpoint(nano, "first Music playback");
    control_input(nano, &mut seq, Event::Back);
    // Navigate from Music through Screen to the USB menu.
    for event in [
        Event::Rotate(-2),
        Event::Select,
        Event::Rotate(2),
        Event::Select,
    ] {
        control_input(nano, &mut seq, event);
    }
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(nano), 4);
    assert_eq!(nano.board.read(CRU_BASE + 0xc4, 4).unwrap() & 2, 0);
    checkpoint(nano, "USB File");
    nano.input(Event::Back);
    nano.run(18_000_000).unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    sd_retired(nano);
    checkpoint(nano, "return from USB File");

    for event in [Event::Rotate(-1), Event::Select] {
        control_input(nano, &mut seq, event);
    }
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(nano), 3);
    sd_retired(nano);
    checkpoint(nano, "USB DAC");
    nano.input(Event::Back);
    nano.run(18_000_000).unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(nano), 1);
    checkpoint(nano, "return from USB DAC");
    for event in [Event::Back, Event::Rotate(2), Event::Select] {
        control_input(nano, &mut seq, event);
    }
    assert_eq!(owner(nano), 2);
    checkpoint(nano, "resumed Music playback");
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_usb_dac_music_handoff() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    music_usb_file_usb_dac_music_handoff(&mut nano, |_, _| {});
}

#[test]
#[ignore = "requires a private --mount-index ELF via NANO_RX"]
fn linked_mount_index_writes_interior_and_preserves_guards_through_usb_handoff() {
    const START: u32 = 0x0300_b000;
    const WORDS: u32 = 20 * 1024 / 4;
    const GUARD_WORDS: u32 = 256 / 4;

    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    let seed = |word| 0x5a5a_0000 | word;
    for word in 0..WORDS {
        nano.board.write(START + word * 4, 4, seed(word)).unwrap();
    }

    music_usb_file_usb_dac_music_handoff(&mut nano, |nano, stage| {
        for word in (0..GUARD_WORDS).chain(WORDS - GUARD_WORDS..WORDS) {
            let address = START + word * 4;
            assert_eq!(
                nano.board.read(address, 4).unwrap(),
                seed(word),
                "mount index guard changed at {address:#010x} during {stage}"
            );
        }
    });

    let changed = (GUARD_WORDS..WORDS - GUARD_WORDS)
        .filter(|&word| nano.board.read(START + word * 4, 4).unwrap() != seed(word))
        .count();
    // Allow layout and padding changes while requiring writes across most of the interior.
    assert!(
        changed > 4500,
        "expected mount index writes with a --mount-index ELF, found {changed} changed words"
    );
}

#[test]
#[ignore = "requires a private --ram-observe ELF via NANO_RX"]
fn private_ram_observation_matches_seed_and_fresh_reads() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    let mut words = [0u32; 5120];
    for (i, word) in words.iter_mut().enumerate() {
        *word = (i as u32).wrapping_mul(0xa531_194d) ^ 0xdead_beef;
        nano.board
            .write(0x0300_b000 + i as u32 * 4, 4, *word)
            .unwrap();
    }
    let summary = |words: &[u32]| {
        let hash = words
            .iter()
            .fold(0x811c_9dc5u32, |h, w| (h ^ w).wrapping_mul(0x0100_0193));
        [hash, words[0], words[5119]]
    };
    let initial = summary(&words);
    nano.device_enumerate().unwrap();
    for seq in 1..=2 {
        let mut request = [0u8; 64];
        request[..4].copy_from_slice(&[1, 0x1d, seq, 0]);
        let reply = nano.device_exchange(&request).unwrap();
        assert_eq!(reply[..4], [1, 0x9d, seq, 0]);
        assert_eq!(&reply[4..8], b"RAM1");
        assert_eq!(reply[8], 0);
        let expected = initial
            .into_iter()
            .chain(summary(&words))
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(reply[12..36], expected);
        for (i, &word) in words.iter().enumerate() {
            assert_eq!(
                nano.board.read(0x0300_b000 + i as u32 * 4, 4).unwrap(),
                word
            );
        }
        // Simulate an unexpected interior write without changing either boundary.
        words[2301] ^= 1;
        nano.board
            .write(0x0300_b000 + 2301 * 4, 4, words[2301])
            .unwrap();
    }
}

const PATTERN_START: u32 = 0x0300_b000;
const PATTERN_END: u32 = 0x0301_0000;

fn pattern_request(seq: u8, page: u8) -> [u8; 64] {
    let mut request = [0; 64];
    request[..5].copy_from_slice(&[1, 0x1e, seq, 0, page]);
    request[5..13].copy_from_slice(b"WRAMPAT1");
    request
}

fn pattern_reply(request: &[u8; 64], status: u8) -> [u8; 64] {
    let mut reply = [0; 64];
    reply[..4].copy_from_slice(&[1, 0x9e, request[2], request[3]]);
    reply[4..8].copy_from_slice(b"RPT1");
    reply[8] = status;
    reply[9] = request[4];
    reply
}

fn pattern_seed() -> (Nano, Vec<u32>) {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    let words = (0..(PATTERN_END - PATTERN_START) / 4)
        .map(|i| {
            let word = i.wrapping_mul(0xa531_194d) ^ 0xdead_beef;
            nano.board.write(PATTERN_START + i * 4, 4, word).unwrap();
            word
        })
        .collect();
    (nano, words)
}

fn assert_pattern_seed(nano: &mut Nano, words: &[u32]) {
    for (i, &expected) in words.iter().enumerate() {
        let address = PATTERN_START + i as u32 * 4;
        assert_eq!(
            nano.board.read(address, 4).unwrap(),
            expected,
            "{address:#x}"
        );
    }
}

#[test]
#[ignore = "requires a private ram-pattern ELF via NANO_RX"]
fn private_ram_pattern_restores_every_page_and_rejects_invalid_requests() {
    let (mut nano, mut words) = pattern_seed();
    nano.mount(vec![(
        "TRACK.flac".into(),
        include_bytes!("testdata/replay-96000-24.flac").to_vec(),
    )])
    .unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(&mut nano), 1);

    let guards = [PATTERN_START - 4, PATTERN_END]
        .map(|address| (address, nano.board.read(address, 4).unwrap()));

    for page in 0..5 {
        let request = pattern_request(page + 1, page);
        assert_eq!(
            nano.device_exchange(&request).unwrap(),
            pattern_reply(&request, 0)
        );
        assert_pattern_seed(&mut nano, &words);
        for (address, original) in guards {
            assert_eq!(nano.board.read(address, 4).unwrap(), original);
        }
    }
    assert!(nano.playback_probe().stack_floors_intact);

    for (offset, value) in [(4, 5), (5, 0), (63, 1)] {
        let mut request = pattern_request(6, 0);
        request[offset] = value;
        assert_eq!(
            nano.device_exchange(&request).unwrap(),
            pattern_reply(&request, 2)
        );
        assert_pattern_seed(&mut nano, &words);
    }

    let address = PATTERN_START + 137 * 4;
    words[137] ^= 1;
    nano.board.write(address, 4, words[137]).unwrap();
    let request = pattern_request(7, 0);
    assert_eq!(
        nano.device_exchange(&request).unwrap(),
        pattern_reply(&request, 3)
    );
    assert_pattern_seed(&mut nano, &words);
    words[137] ^= 1;
    nano.board.write(address, 4, words[137]).unwrap();

    let mut seq = 8;
    control_input(&mut nano, &mut seq, Event::Select);
    assert_eq!(owner(&mut nano), 2);
    let request = pattern_request(9, 0);
    assert_eq!(
        nano.device_exchange(&request).unwrap(),
        pattern_reply(&request, 1)
    );
    assert_pattern_seed(&mut nano, &words);
}

#[test]
#[ignore = "requires a private ram-pattern ELF via NANO_RX"]
fn private_ram_pattern_restores_on_fault_and_latches_closed() {
    for (fault, transient) in [
        (PATTERN_START - 4, false),
        (PATTERN_END, false),
        (PATTERN_START + 0x4320, true),
    ] {
        let (mut nano, words) = pattern_seed();
        nano.device_enumerate().unwrap();
        let request = pattern_request(1, 0);
        let original_fault_word = nano.board.read(fault, 4).unwrap();

        // Deliver SET_REPORT directly so the simulator can interrupt the
        // exchange after the first pattern store but before verification.
        nano.board
            .usb()
            .setup(&[0x21, 9, 0, 3, 0, 0, 64, 0])
            .unwrap();
        for _ in 0..1000 {
            nano.run(1024).unwrap();
            let usb = nano.board.usb();
            if usb.out_enabled() && usb.arm_out_allocated() == 64 {
                break;
            }
        }
        assert_eq!(nano.board.usb().arm_out_allocated(), 64);
        nano.board.usb().out(&request).unwrap();
        for _ in 0..5000 {
            nano.run(64).unwrap();
            if nano.board.read(PATTERN_START, 4).unwrap() != words[0] {
                break;
            }
        }
        assert_eq!(
            nano.board.read(PATTERN_START, 4).unwrap(),
            PATTERN_START.wrapping_mul(0x9e37_79b1)
        );
        nano.board.write(fault, 4, original_fault_word ^ 1).unwrap();
        if transient {
            // Keep the other-page change live until restoration begins.
            for _ in 0..5000 {
                nano.run(64).unwrap();
                if nano.board.read(PATTERN_START, 4).unwrap() == words[0] {
                    break;
                }
            }
            assert_eq!(nano.board.read(PATTERN_START, 4).unwrap(), words[0]);
            nano.board.write(fault, 4, original_fault_word).unwrap();
        }
        for _ in 0..1000 {
            nano.run(1024).unwrap();
            if nano.board.usb().in_ready() {
                break;
            }
        }
        assert!(nano.board.usb().take_in().unwrap().is_empty());
        assert_eq!(
            nano.device_receive().unwrap(),
            pattern_reply(&request, if transient { 4 } else { 5 })
        );
        assert_pattern_seed(&mut nano, &words);

        if !transient {
            assert_eq!(nano.board.read(fault, 4).unwrap(), original_fault_word ^ 1);
            nano.board.write(fault, 4, original_fault_word).unwrap();
        }
        let retry = pattern_request(2, 1);
        assert_eq!(
            nano.device_exchange(&retry).unwrap(),
            pattern_reply(&retry, 6)
        );
        assert_pattern_seed(&mut nano, &words);
    }
}
