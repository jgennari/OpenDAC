//! Physical wheel gestures against the linked Nano firmware.
use opendac::{
    device_protocol::{
        framebuffer,
        power::{self, Command, Stage},
    },
    ui::{Event, Framebuffer, Ui, UsbMode},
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
    let nano = Nano::load(&image).unwrap();
    assert_eq!(nano.power_hold_output(), Some(true), "loader latch");
    nano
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
    nano.set_power_inputs(false, false);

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
    advance(&mut nano, 1_850);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    assert!(nano.playback_probe().tx, "shorter Back stopped the WAV");

    nano.input(Event::WheelRelease);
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

    advance(&mut nano, 1_200);
    assert_eq!(
        nano.power_hold_output(),
        Some(true),
        "Sleep released power hold"
    );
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
    assert_eq!(nano.power_hold_output(), Some(true), "waking from Sleep");
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn usb_shutdown_during_wheel_standby_cannot_be_woken() {
    let mut nano = player();
    // HID remains available regardless of the injected B-valid signal.
    nano.set_power_inputs(false, false);
    advance(&mut nano, 350);
    // The top switch is sampled before any host enumerates Control.
    nano.input(Event::WheelPress);
    advance(&mut nano, 3_100);
    nano.input(Event::WheelRelease);
    advance(&mut nano, 300);
    assert_ne!(nano.frame(), &[0; 512], "a short hold entered standby");

    nano.input(Event::WheelPress);
    advance(&mut nano, 1_850);
    nano.input(Event::WheelRelease);
    advance(&mut nano, 350);
    assert_eq!(nano.frame(), &[0; 512]);
    nano.device_enumerate().unwrap();
    assert_eq!(
        power_command(&mut nano, Command::Shutdown),
        Stage::Quiesced as u8
    );
    advance(&mut nano, 1_200);
    click(&mut nano);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    assert_eq!(nano.frame(), &[0; 512]);
    assert_eq!(
        nano.power_hold_output(),
        Some(true),
        "explicit HID Shutdown"
    );
}

fn navigate(nano: &mut Nano, events: &[Event]) {
    for &event in events {
        nano.input(event);
        advance(nano, 250);
    }
}

fn advance_hold_to(nano: &mut Nano, pressed_at: u64, millis: u32) {
    // USB enumeration and status exchanges also advance the simulated clock.
    let elapsed_ms = (nano.cycles() - pressed_at) / 48_000;
    advance(nano, millis - u32::try_from(elapsed_ms).unwrap());
}

fn hold_through_back_and_standby(nano: &mut Nano, back_frame: &[u8; 512]) {
    let pressed_at = nano.cycles();
    nano.input(Event::WheelPress);
    advance(nano, 1_200);
    assert!(
        nano.frame() == back_frame,
        "shorter hold did not navigate Back"
    );
    nano.device_enumerate()
        .expect("Back did not restore Control");
    assert_eq!(power_command(nano, Command::Status), Stage::Running as u8);

    advance_hold_to(nano, pressed_at, 1_850);
    assert_stage(nano, opendac::ui::display::WheelStage::Sleep);
    assert_ne!(nano.frame(), &[0; 512], "entered standby before release");
    assert_eq!(power_command(nano, Command::Status), Stage::Running as u8);

    nano.input(Event::WheelRelease);
    advance(nano, 450);
    assert!(nano.frame() == &[0; 512], "still awake after Sleep release");
    assert_eq!(power_command(nano, Command::Status), Stage::Quiesced as u8);
    let stopped = nano.playback_probe();
    assert!(stopped.sd_idle && stopped.cal_idle && !stopped.tx && stopped.dma_channels == 0);

    advance(nano, 800);
    assert_eq!(nano.frame(), &[0; 512], "old release woke the panel");
    click(nano);
    assert!(
        nano.frame() == back_frame,
        "fresh click did not restore the Back page"
    );
    assert_eq!(power_command(nano, Command::Status), Stage::Running as u8);
    assert_eq!(nano.playback_probe().dma_arms, stopped.dma_arms);
}

fn usb_hold(mode: UsbMode, detents: i32) {
    let mut nano = player();
    if mode == UsbMode::File {
        nano.mount(vec![("ALBUM/TRACK.WAV".into(), wav())]).unwrap();
    }
    advance(&mut nano, 350);
    let browse = [Event::Rotate(-2), Event::Select, Event::Rotate(detents)];
    navigate(&mut nano, &browse);
    let selector = *nano.frame();
    nano.input(Event::Select);
    advance(&mut nano, 1_000);

    let mut ui = Ui::nano();
    ui.set_battery(opendac::battery::Battery {
        level: Some(3), // Virtual Nano boots with 800 counts.
        ..Default::default()
    });
    ui.enable_music();
    ui.enable_usb();
    for event in browse.into_iter().chain([Event::Select]) {
        ui.nano_input(event);
    }
    assert_eq!(ui.usb_mode(), mode);
    let mut waiting = Framebuffer::default();
    ui.render(&mut waiting);
    assert!(
        framebuffer(nano.frame()) == waiting,
        "firmware did not reach the {mode:?} waiting screen"
    );
    hold_through_back_and_standby(&mut nano, &selector);
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn wheel_standby_from_usb_dac_waiting() {
    usb_hold(UsbMode::Dac, 1);
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn wheel_standby_from_usb_file_waiting() {
    usb_hold(UsbMode::File, 2);
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn wheel_standby_from_nested_settings() {
    let mut nano = player();
    advance(&mut nano, 350);
    let browse = [Event::Rotate(-1), Event::Select];
    navigate(&mut nano, &browse);
    let settings = *nano.frame();
    navigate(&mut nano, &[Event::Select]);

    let mut ui = Ui::nano();
    ui.set_battery(opendac::battery::Battery {
        level: Some(3), // Virtual Nano boots with 800 counts.
        ..Default::default()
    });
    ui.enable_music();
    ui.enable_usb();
    for event in browse.into_iter().chain([Event::Select]) {
        ui.nano_input(event);
    }
    let mut editor = Framebuffer::default();
    ui.render(&mut editor);
    assert!(
        framebuffer(nano.frame()) == editor,
        "setting editor did not open"
    );

    hold_through_back_and_standby(&mut nano, &settings);
}

fn music_attenuation(nano: &mut Nano) -> u8 {
    assert!(
        nano.playback_probe().tx && nano.codec_unmuted(),
        "Music did not reach unmuted playback"
    );
    nano.codec_events()
        .iter()
        .rfind(|event| event.register == 0x090002)
        .expect("missing playback attenuation write")
        .value
}

fn start_music(nano: &mut Nano) -> u8 {
    nano.clear_codec_events();
    nano.input(Event::Select);
    // Allow the codec's gradual startup gain ramp to settle.
    advance(nano, 1_250);
    music_attenuation(nano)
}

fn music_with_raised_volume() -> (Nano, u8) {
    let mut nano = player();
    nano.mount(vec![
        ("ALBUM/FIRST.WAV".into(), wav()),
        ("ALBUM/SECOND.WAV".into(), wav()),
    ])
    .unwrap();
    advance(&mut nano, 350);
    nano.device_enumerate().unwrap();
    navigate(&mut nano, &[Event::Select; 3]);

    let initial = start_music(&mut nano);
    nano.input(Event::Rotate(-12));
    advance(&mut nano, 1_250);
    let raised = music_attenuation(&mut nano);
    assert!(raised < initial, "wheel did not raise Music volume");
    // The public IRQ gain curve maps 15% to 124 half-dB steps.
    assert!(raised < 124, "Music volume did not exceed 15%");
    (nano, raised)
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn linked_music_volume_survives_stop_and_another_song() {
    let (mut nano, raised) = music_with_raised_volume();

    nano.input(Event::Stop);
    advance(&mut nano, 1_000);
    assert!(!nano.playback_probe().tx && !nano.codec_unmuted());
    let first = *nano.frame();
    navigate(&mut nano, &[Event::Rotate(1)]);
    assert_ne!(*nano.frame(), first, "second track was not highlighted");

    assert_eq!(
        start_music(&mut nano),
        raised,
        "another song did not use the selected Music volume"
    );
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn linked_music_volume_survives_wheel_standby() {
    let (mut nano, raised) = music_with_raised_volume();

    nano.input(Event::WheelPress);
    advance(&mut nano, 1_850);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    assert!(
        nano.playback_probe().tx,
        "playback stopped before standby {:?} {:?}",
        nano.playback_probe(),
        nano.device_ntv1(12)
    );
    nano.input(Event::WheelRelease);
    advance(&mut nano, 450);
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
    assert!(!nano.playback_probe().tx && !nano.codec_unmuted());
    advance(&mut nano, 150);
    click(&mut nano);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    advance(&mut nano, 500);
    assert!(!nano.playback_probe().tx, "wake resumed playback");
    // The remounted Files view opens at its root. Reenter the album.
    navigate(&mut nano, &[Event::Select]);

    assert_eq!(
        start_music(&mut nano),
        raised,
        "new playback after wake did not use the selected Music volume"
    );
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn shutdown_hold_cancels_on_early_release_and_ignores_click_after_commit() {
    let mut nano = player();
    advance(&mut nano, 350);
    nano.device_enumerate().unwrap();
    nano.set_power_inputs(false, false);
    for duration in [1_200, 3_100] {
        nano.input(Event::WheelPress);
        advance(&mut nano, duration);
        if duration == 3_100 {
            assert_stage(&nano, opendac::ui::display::WheelStage::Shutdown);
        }
        nano.input(Event::WheelRelease);
        advance(&mut nano, 300);
        assert_eq!(
            power_command(&mut nano, Command::Status),
            Stage::Running as u8
        );
        assert_ne!(nano.frame(), &[0; 512]);
        assert_eq!(nano.power_hold_output(), Some(true));
    }

    nano.input(Event::WheelPress);
    advance(&mut nano, 4_300);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    advance(&mut nano, 1_200);
    assert_eq!(nano.power_hold_output(), Some(true), "wheel still pressed");

    nano.input(Event::WheelRelease);
    advance(&mut nano, 1_200);
    assert_eq!(nano.power_hold_output(), Some(false), "shutdown on battery");
    click(&mut nano);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    assert_eq!(nano.frame(), &[0; 512]);
    assert_eq!(nano.power_hold_output(), Some(false));
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn wheel_shutdown_requires_continuous_usb_detach_before_latch_drop() {
    let mut nano = player();
    nano.set_power_inputs(true, false);
    advance(&mut nano, 350);
    nano.device_enumerate().unwrap();

    nano.input(Event::WheelPress);
    advance(&mut nano, 4_300);
    nano.input(Event::WheelRelease);
    advance(&mut nano, 1_200);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    assert_eq!(nano.power_hold_output(), Some(true), "USB still attached");

    nano.set_power_inputs(false, false);
    advance(&mut nano, 600);
    assert_eq!(nano.power_hold_output(), Some(true));
    nano.set_power_inputs(true, false);
    advance(&mut nano, 100);
    assert_eq!(nano.power_hold_output(), Some(true));

    nano.set_power_inputs(false, false);
    advance(&mut nano, 950);
    assert_eq!(nano.power_hold_output(), Some(true), "USB detach settle");
    advance(&mut nano, 150);
    assert_eq!(nano.power_hold_output(), Some(false), "USB detach settled");
}

fn assert_stage(nano: &Nano, stage: opendac::ui::display::WheelStage) {
    let mut expected = Framebuffer::default();
    assert!(
        (0..=21).any(|bars| {
            opendac::ui::display::draw_wheel_hold(&mut expected, stage, bars);
            framebuffer(nano.frame()) == expected
        }),
        "missing {stage:?} preview"
    );
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn low_battery_needs_an_uninterrupted_run_and_stops_playback_until_reset() {
    let mut nano = player();
    nano.mount(vec![("ALBUM/TRACK.WAV".into(), wav())]).unwrap();
    advance(&mut nano, 350);
    nano.device_enumerate().unwrap();
    // Each low interval alone falls short of 21 conversions, but any two
    // combined exceed the threshold. Exercise each reset independently.
    for (sample, usb, duration) in [
        (Some(706), false, 3100),
        (Some(707), false, 500),
        (Some(706), false, 3100),
        (None, false, 2400),
        (Some(706), false, 3100),
        (Some(706), true, 5500),
    ] {
        nano.set_power_inputs(usb, false);
        nano.set_battery_adc(sample);
        advance(&mut nano, duration);
        assert_eq!(
            power_command(&mut nano, Command::Status),
            Stage::Running as u8
        );
        assert_eq!(nano.power_hold_output(), Some(true));
    }
    navigate(&mut nano, &[Event::Select; 3]);
    nano.input(Event::Play);
    advance(&mut nano, 500);
    assert!(nano.playback_probe().tx);
    nano.set_power_inputs(false, false);
    advance(&mut nano, 4700);
    assert!(nano.playback_probe().tx);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Running as u8
    );
    let mut stage = Stage::Running as u8;
    for _ in 0..50 {
        advance(&mut nano, 20);
        stage = power_command(&mut nano, Command::Status);
        if stage == Stage::Quiesced as u8 {
            break;
        }
    }
    assert_eq!(stage, Stage::Quiesced as u8);
    assert_eq!(nano.power_hold_output(), Some(true), "just quiesced");
    let stopped = nano.playback_probe();
    assert!(!stopped.tx && stopped.dma_channels == 0 && stopped.irq_closed);
    assert!(stopped.sd_idle && stopped.cal_idle && !stopped.codec_awake);
    advance(&mut nano, 900);
    assert_eq!(
        nano.power_hold_output(),
        Some(true),
        "low-battery shutdown settle"
    );
    advance(&mut nano, 250);
    assert_eq!(
        nano.power_hold_output(),
        Some(false),
        "low-battery shutdown settled"
    );
    nano.set_power_inputs(true, false);
    click(&mut nano);
    assert_eq!(nano.frame(), &[0; 512]);
    assert_eq!(
        power_command(&mut nano, Command::Status),
        Stage::Quiesced as u8
    );
    assert_eq!(nano.power_hold_output(), Some(false));
}
