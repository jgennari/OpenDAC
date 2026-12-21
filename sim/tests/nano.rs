//! Offline end-to-end check with the linked player. Never opens HID or an audio device.
use echolab::ui::Event;
use echolab_sim::nano::Nano;
use std::path::Path;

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

fn player_image(root: &Path) -> Vec<u8> {
    let path = std::env::var_os("NANO_RX")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("target/live-player-verify/thumbv7m-none-eabi/release/menu"));
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

#[test]
#[ignore = "requires scripts/live-size.sh --player and a release build for speed"]
fn linked_player() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut nano = Nano::load(&player_image(root)).unwrap();
    // Independent reference from the linked Cortex-M3 USB control replay.
    let home = advance(&mut nano, 24);
    assert_eq!(home, 0x584c2f94);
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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let elf = player_image(root);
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
        // Player → Folders → SD → track. Discard the DAC's low-level startup sequence.
        for _ in 0..3 {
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
