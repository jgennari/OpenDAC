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

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_usb_dac_music_handoff() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    nano.mount(vec![(
        "TRACK.flac".into(),
        include_bytes!("testdata/replay-96000-24.flac").to_vec(),
    )])
    .unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(&mut nano), 1);
    let mut seq = 1;
    control_input(&mut nano, &mut seq, Event::Select);
    assert_eq!(owner(&mut nano), 2);
    control_input(&mut nano, &mut seq, Event::Back);
    // Navigate from Music through Screen to the USB menu.
    for event in [
        Event::Rotate(-2),
        Event::Select,
        Event::Rotate(2),
        Event::Select,
    ] {
        control_input(&mut nano, &mut seq, event);
    }
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(&mut nano), 4);
    assert_eq!(nano.board.read(CRU_BASE + 0xc4, 4).unwrap() & 2, 0);
    nano.input(Event::Back);
    nano.run(18_000_000).unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(&mut nano), 1);
    sd_retired(&mut nano);

    for event in [Event::Rotate(-1), Event::Select] {
        control_input(&mut nano, &mut seq, event);
    }
    nano.run(18_000_000).unwrap();
    assert_eq!(owner(&mut nano), 3);
    sd_retired(&mut nano);
    nano.input(Event::Back);
    nano.run(18_000_000).unwrap();
    nano.device_enumerate().unwrap();
    assert_eq!(owner(&mut nano), 1);
    for event in [Event::Back, Event::Rotate(2), Event::Select] {
        control_input(&mut nano, &mut seq, event);
    }
    assert_eq!(owner(&mut nano), 2);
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
