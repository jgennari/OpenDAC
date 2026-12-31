//! Display inactivity and wheel wake against the linked Nano firmware.
use opendac::ui::Event;
use opendac_sim::nano::Nano;

const RATE: u32 = 48_000;
const TRACK_FRAMES: u32 = 24 * RATE;
const BLANK: [u8; 512] = [0; 512];

fn wav(frames: u32) -> Vec<u8> {
    let size = frames * 4;
    let mut data = Vec::with_capacity(44 + size as usize);
    data.extend(b"RIFF");
    data.extend((36 + size).to_le_bytes());
    data.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    data.extend(RATE.to_le_bytes());
    data.extend((RATE * 4).to_le_bytes());
    data.extend(b"\x04\0\x10\0data");
    data.extend(size.to_le_bytes());
    // Constant, opposite-polarity PCM makes even a single silent frame detectable.
    for _ in 0..frames {
        data.extend(8192_i16.to_le_bytes());
        data.extend((-4096_i16).to_le_bytes());
    }
    data
}

fn advance(nano: &mut Nano, millis: u32, playing: bool) {
    let start = nano.cycles();
    let mut frames = 0;
    for chunk in (0..millis).step_by(40) {
        // Nano::run budgets two core cycles per unit at 48 MHz.
        nano.run((millis - chunk).min(40) * 24_000).unwrap();
        let pcm = nano.drain();
        if playing {
            let stereo = pcm.chunks_exact(2);
            assert!(stereo.remainder().is_empty());
            frames += stereo.len() as u64;
            for pair in stereo {
                let (left, right) = (i32::from(pair[0]), i32::from(pair[1]));
                assert!(
                    left > 32 && (left + 2 * right).abs() <= 2,
                    "unexpected PCM {pair:?} at cycle {}",
                    nano.cycles()
                );
            }
        }
    }
    if playing {
        let elapsed = nano.cycles() - start;
        assert!(
            (elapsed / 1_000..=elapsed.div_ceil(1_000)).contains(&frames),
            "expected 48 kHz throughout {millis} ms, got {frames} frames"
        );
    }
}

fn progress(nano: &mut Nano, seq: u16) -> u32 {
    let status = nano.device_ntv1(seq).unwrap();
    assert_eq!(
        &status[..2],
        &[2, RATE],
        "WAV transport changed: {status:?}"
    );
    assert_eq!(status[3], TRACK_FRAMES, "active track changed: {status:?}");
    assert_eq!(
        [status[4], status[6]],
        [0, 0],
        "fault or underrun: {status:?}"
    );
    status[2]
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn display_timeout_and_wheel_wake_preserve_playback_and_library_cursor() {
    use Event::{Back, Play, Rotate, Select, WheelPress, WheelRelease};

    let path = opendac_xtask::player::test_image();
    let image =
        std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let mut nano = Nano::load(&image).unwrap();
    nano.mount(vec![
        ("FIRST.WAV".into(), wav(TRACK_FRAMES)),
        ("NEXT.WAV".into(), wav(RATE)),
    ])
    .unwrap();
    advance(&mut nano, 350, false);
    nano.device_enumerate().unwrap();

    for event in [
        Rotate(4), // Settings
        Select,
        Select,    // Screen Timeout
        Rotate(1), // 15 seconds
        Select,
        Back,
        Rotate(-4), // Player
        Select,
        Select, // Files, with FIRST.WAV highlighted
    ] {
        nano.input(event);
        // Let the simulated Back hold and release finish before the next input.
        advance(&mut nano, if event == Back { 650 } else { 250 }, false);
    }
    nano.input(Play);
    advance(&mut nano, 750, false);

    nano.input(Back);
    advance(&mut nano, 1_500, true);
    let first = *nano.frame();
    let started = progress(&mut nano, 1);
    nano.drain();

    nano.input(Rotate(1)); // Highlight NEXT.WAV while FIRST.WAV plays.
    advance(&mut nano, 250, true);
    let selected = *nano.frame();
    assert_ne!(
        &selected[128..],
        &first[128..],
        "wheel did not move the cursor"
    );

    nano.input(Play); // Reopen Now Playing without changing the library cursor.
    advance(&mut nano, 14_750, true);
    let playing = *nano.frame();
    assert_ne!(playing, BLANK, "OLED timed out early");
    assert_eq!(
        playing[3] & 0x7f,
        0x7f,
        "expected Now Playing before timeout"
    );

    advance(&mut nano, 500, true);
    assert_eq!(nano.frame(), &BLANK, "OLED missed the 15-second timeout");
    advance(&mut nano, 500, true);
    assert_eq!(nano.frame(), &BLANK, "OLED woke without input");
    let asleep = progress(&mut nano, 2);
    assert!(
        asleep > started + 15 * RATE,
        "track did not advance through timeout"
    );
    nano.drain();

    nano.input(WheelPress);
    advance(&mut nano, 70, true);
    nano.input(WheelRelease);
    advance(&mut nano, 250, true);
    assert_eq!(
        &nano.frame()[..128],
        &playing[..128],
        "wake click did not restore the playing track"
    );
    let awake = progress(&mut nano, 3);
    assert!(
        awake > asleep && awake < TRACK_FRAMES,
        "wake lost playback position"
    );
    nano.drain();

    nano.input(Back);
    advance(&mut nano, 1_500, true);
    // The first OLED page includes live progress. Compare all library rows.
    assert!(
        nano.frame()[128..] == selected[128..],
        "wake lost the library cursor"
    );
}

#[test]
#[ignore = "requires a linked Virtual Nano ELF and a release build"]
fn idle_shutdown_restarts_after_input_and_releases_hold() {
    use Event::{Rotate, Select};
    use opendac::device_protocol::power::{self, Command, Stage};
    let image = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let mut nano = Nano::load(&image).unwrap();
    advance(&mut nano, 350, false);
    nano.device_enumerate().unwrap();
    // Default Always On, Auto Power Off changed from five minutes to one.
    for e in [Rotate(4), Select, Rotate(1), Select, Rotate(-2), Select] {
        nano.input(e);
        advance(&mut nano, 250, false);
    }
    advance(&mut nano, 3_000, false);
    nano.input(Rotate(1));
    advance(&mut nano, 59_500, false);
    assert_ne!(nano.frame(), &BLANK);
    assert_eq!(nano.power_hold_output(), Some(true));
    let status = |nano: &mut Nano| {
        let report = nano
            .device_exchange(&power::request(1, Command::Status))
            .unwrap();
        assert_eq!(&report[4..8], b"PWR1");
        assert_eq!(report[9], 0);
        report[8]
    };
    assert_eq!(status(&mut nano), Stage::Running as u8);
    advance(&mut nano, 950, false);
    assert_eq!(status(&mut nano), Stage::Quiesced as u8);
    assert_eq!(nano.frame(), &BLANK);
    assert_eq!(nano.power_hold_output(), Some(true));
    advance(&mut nano, 1_100, false);
    assert_eq!(nano.power_hold_output(), Some(false));
}
