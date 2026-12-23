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
    checkpoint(nano, "Control before Music");
    let mut seq = 1;
    control_input(nano, &mut seq, Event::Select);
    assert_eq!(owner(nano), 2);
    checkpoint(nano, "first Music entry");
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
    checkpoint(nano, "Music re-entry");
}

fn reserved_words() -> impl Iterator<Item = u32> {
    use opendac::nano_layout::{CODEC_BASE, CRASH_BASE, PAGE};
    (CRASH_BASE + PAGE..CODEC_BASE).step_by(4)
}

pub(super) fn seed_reserved(nano: &mut Nano) {
    for address in reserved_words() {
        nano.board.write(address, 4, !address).unwrap();
    }
}

pub(super) fn check_reserved(nano: &mut Nano, stage: &str) {
    for address in reserved_words() {
        assert_eq!(
            nano.board.read(address, 4).unwrap(),
            !address,
            "reserved RAM changed at {address:#010x} during {stage}"
        );
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_music_usb_file_usb_dac_music_handoff() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&data).unwrap();
    seed_reserved(&mut nano);
    music_usb_file_usb_dac_music_handoff(&mut nano, check_reserved);
}
