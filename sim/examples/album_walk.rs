//! Capture the same album task on two linked Nano images, without an audio device.
use opendac::ui::Event::{self, *};
use opendac_sim::nano::Nano;
use std::path::Path;

fn capture(nano: &Nano, dir: &Path, name: &str) {
    let frame = opendac::device_protocol::framebuffer(nano.frame());
    let mut img = tiny_skia::Pixmap::new(128, 32).unwrap();
    for (i, pixel) in img.data_mut().chunks_exact_mut(4).enumerate() {
        let v = if frame.pixel(i % 128, i / 128) {
            255
        } else {
            0
        };
        pixel.copy_from_slice(&[v, v, v, 255]);
    }
    img.save_png(dir.join(format!("{name}.png"))).unwrap();
}

fn wave_frames(frames: usize) -> Vec<u8> {
    let size = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(48_000_u32.to_le_bytes());
    wav.extend(192_000_u32.to_le_bytes());
    wav.extend(4_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    for frame in 0..frames {
        let sample = if frame % 240 < 120 { 8_192_i16 } else { -8_192 };
        wav.extend(sample.to_le_bytes());
        wav.extend((-sample / 2).to_le_bytes());
    }
    wav
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert!(
        matches!(args.len(), 3 | 4),
        "album_walk IMAGE OUTPUT_DIR [--v050|--timing]"
    );
    let dir = Path::new(&args[2]);
    std::fs::create_dir_all(dir).unwrap();
    let mut nano = Nano::load(&std::fs::read(&args[1]).unwrap()).unwrap();
    let timing = args.get(3).is_some_and(|s| s == "--timing");
    let track = wave_frames(48000 * if timing { 16 } else { 6 });
    nano.mount(
        [
            "01 Arrival",
            "02 Midnight Train",
            "03 After the Last Ferry",
            "04 Harbour Lights LIVE",
            "05 Harbour Lights DEMO",
        ]
        .map(|name| (format!("Late Trains/{name}.wav"), track.to_vec()))
        .to_vec(),
    )
    .unwrap();
    nano.run(24_000_000).unwrap();
    nano.drain();
    let steps = std::cell::Cell::new(0);
    let action = |nano: &mut Nano, event: Event, name: &str| {
        nano.input(event);
        nano.run(if matches!(name, "live" | "demo" | "separate") {
            20_000_000
        } else {
            48_000_000
        })
        .unwrap();
        nano.drain();
        steps.set(steps.get() + 1);
        capture(nano, dir, name);
    };
    action(&mut nano, Select, "library");
    if args.get(3).is_some_and(|s| s == "--v050") {
        action(&mut nano, Select, "source");
    }
    action(&mut nano, Select, "albums");
    action(&mut nano, Select, "tracks");
    action(&mut nano, Next, "focus");
    nano.input(Select);
    let mut elapsed = 0;
    loop {
        nano.run(100_000).unwrap();
        elapsed += 100_000;
        if nano.drain().into_iter().any(|s| s != 0) {
            break;
        }
        assert!(elapsed < 25_000_000, "no PCM after track selection");
    }
    println!(
        "{} actions, first nonzero PCM by {} guest steps after selection",
        steps.get() + 1,
        elapsed
    );
    nano.run(43_000_000).unwrap();
    nano.drain();
    capture(&nano, dir, "playing");
    if timing {
        // Sample the changed region every ~4 ms, excluding the moving progress strip in the list header.
        for (name, event, range) in [
            ("volume", Rotate(-1), 128..256),
            ("browse", Select, 128..512),
            ("move", Next, 128..512),
        ] {
            let initial = nano.frame()[range.clone()].to_vec();
            let start = nano.cycles();
            nano.input(event);
            let mut samples = vec![];
            for _ in 0..220 {
                nano.run(100_000).unwrap();
                samples.push((
                    (nano.cycles() - start) / 48000,
                    nano.frame()[range.clone()].to_vec(),
                ));
                nano.drain();
            }
            let final_image = &samples.last().unwrap().1;
            assert_ne!(initial, *final_image);
            println!(
                "{} settled at {} ms",
                name,
                samples
                    .iter()
                    .find(|(_, frame)| frame == final_image)
                    .unwrap()
                    .0
            );
            capture(&nano, dir, name);
            nano.run(16_000_000).unwrap();
        }
        return;
    }
    action(&mut nano, Play, "paused");
    action(&mut nano, Select, "browse");
    action(&mut nano, Next, "separate");
    action(&mut nano, Next, "live");
    action(&mut nano, Next, "demo");
    action(&mut nano, Play, "return");
}
