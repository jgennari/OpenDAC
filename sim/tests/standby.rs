//! Physical wheel gestures against the linked Nano firmware.
use opendac::{
    device_protocol::power::{self, Command, Stage},
    ui::Event,
};
use opendac_sim::nano::Nano;

fn advance(nano: &mut Nano, millis: u32) {
    for chunk in (0..millis).step_by(40) {
        nano.run((millis - chunk).min(40) * 24_000).unwrap();
        nano.drain();
    }
}

fn player() -> Nano {
    let image = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    Nano::load(&image).unwrap()
}

fn power_command(nano: &mut Nano, command: Command) -> u8 {
    let reply = nano
        .device_exchange(&power::request(1, command))
        .expect("Control HID power reply");
    assert_eq!(&reply[4..8], b"PWR1");
    assert_eq!(reply[9], 0, "blocked at stage {}", reply[8]);
    reply[8]
}

fn click(nano: &mut Nano) {
    nano.input(Event::WheelPress);
    advance(nano, 70);
    nano.input(Event::WheelRelease);
    advance(nano, 150);
}

fn wav() -> Vec<u8> {
    let size = 48_000_u32 * 4 * 12;
    let mut result = b"RIFF".to_vec();
    result.extend((size + 36).to_le_bytes());
    result.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    result.extend(48_000_u32.to_le_bytes());
    result.extend((48_000_u32 * 4).to_le_bytes());
    result.extend(b"\x04\0\x10\0data");
    result.extend(size.to_le_bytes());
    for frame in 0..size / 4 {
        let sample: i16 = if frame % 240 < 120 { 8192 } else { -8192 };
        result.extend(sample.to_le_bytes());
        result.extend((-sample / 2).to_le_bytes());
    }
    result
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn wheel_standby_retires_active_playback_and_wakes_on_a_fresh_click() {
    let mut nano = player();
    nano.mount(vec![("ALBUM/TRACK.WAV".into(), wav())]).unwrap();

    advance(&mut nano, 350);
    nano.device_enumerate().unwrap();
    assert_ne!(nano.frame(), &[0; 512]);

    for _ in 0..3 {
        nano.input(Event::Select);
        advance(&mut nano, 250);
    }
    nano.input(Event::Play);
    advance(&mut nano, 500);
    assert!(nano.playback_probe().tx, "WAV never started");
    // Begin on Now Playing. The shorter Back hold must keep audio running.
    nano.input(Event::WheelPress);
    advance(&mut nano, 4_800);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    assert!(nano.playback_probe().tx, "shorter Back stopped the WAV");

    advance(&mut nano, 450);
    assert_ne!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    for _ in 0..20 {
        if power_command(&mut nano, Command::Status) == Stage::Quiesced as u8 {
            break;
        }
        advance(&mut nano, 100);
    }
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    assert_eq!(nano.frame(), &[0; 512]);
    let stopped = nano.playback_probe();
    assert!(!stopped.tx && stopped.dma_channels == 0 && stopped.irq_closed);
    assert!(stopped.sd_idle && stopped.cal_idle && stopped.stack_floors_intact);
    assert!(!stopped.codec_awake && !stopped.headphone_rail && !nano.codec_unmuted());

    advance(&mut nano, 650);
    assert_eq!(nano.frame(), &[0; 512], "held wheel woke the panel");
    nano.input(Event::WheelRelease);
    advance(&mut nano, 150);
    assert_eq!(nano.frame(), &[0; 512], "old release woke the panel");
    nano.input(Event::WheelPress);
    advance(&mut nano, 650);
    nano.input(Event::WheelRelease);
    advance(&mut nano, 150);
    assert_eq!(nano.frame(), &[0; 512], "a new long hold woke the panel");
    nano.input(Event::WheelPress);
    advance(&mut nano, 70);
    assert_eq!(nano.frame(), &[0; 512], "wake fired before click release");
    nano.input(Event::WheelRelease);
    advance(&mut nano, 250);
    assert_ne!(nano.frame(), &[0; 512]);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    assert_eq!(nano.playback_probe().dma_arms, stopped.dma_arms);
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn usb_shutdown_during_wheel_standby_cannot_be_woken() {
    let mut nano = player();
    advance(&mut nano, 350);
    // The top switch is sampled before any host enumerates Control.
    nano.input(Event::WheelPress);
    advance(&mut nano, 4_800);
    nano.input(Event::WheelRelease);
    advance(&mut nano, 300);
    assert_ne!(nano.frame(), &[0; 512], "a short hold entered standby");

    nano.input(Event::WheelPress);
    advance(&mut nano, 5_250);
    assert_eq!(nano.frame(), &[0; 512]);
    nano.device_enumerate().unwrap();
    assert_eq!(
        power_command(&mut nano, Command::Shutdown),
        Stage::Quiesced as u8
    );
    nano.input(Event::WheelRelease);
    advance(&mut nano, 150);
    click(&mut nano);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    assert_eq!(nano.frame(), &[0; 512]);
}
