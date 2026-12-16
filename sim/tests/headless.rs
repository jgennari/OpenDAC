use std::{fs, process::Command};

#[test]
fn headless_export_and_legacy_play_are_equivalent() {
    let dir = std::env::temp_dir().join(format!("echolab-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |actions: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_echolab-sim"))
            .current_dir(&dir)
            .args(["--oled", "frame.png"])
            .args(actions)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let frame = tiny_skia::Pixmap::load_png(dir.join("frame.png")).unwrap();
        assert_eq!((frame.width(), frame.height()), (128, 32));
        assert!(frame.pixels().iter().any(|p| p.red() == 255));
        frame
    };

    let home = run(&[]);
    assert_eq!(home.data(), run(&["rotate"]).data());
    let hello = run(&["hello"]);
    assert_ne!(home.data(), hello.data());
    assert_eq!(hello.data(), run(&["rotate", "hello"]).data());
    let expected = echolab::ui::Framebuffer::hello();
    for (i, pixel) in hello.pixels().iter().enumerate() {
        assert_eq!(pixel.red() == 255, expected.pixel(i % 128, i / 128));
    }
    assert_ne!(home.data(), run(&["3", "select", "1"]).data());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

    for (tool, steps, stem, channels, seconds) in [
        ("2", "1", "triangle-440Hz", 1u16, 2u32),
        ("3", "1", "pink", 1, 2),
        ("4", "1", "log-sweep", 1, 10),
        ("5", "3", "invert-right", 2, 2),
    ] {
        run(&[tool, "select", steps, "export"]);
        let wav = fs::read(dir.join(format!("echolab-{stem}-01.wav"))).unwrap();
        let align = channels * 2;
        let rate = u32::from(align) * 48_000;
        let size = rate * seconds;
        assert_eq!(wav.len(), 44 + size as usize);
        assert_eq!(wav[4..8], (size + 36).to_le_bytes());
        assert_eq!(wav[22..24], channels.to_le_bytes());
        assert_eq!(wav[28..32], rate.to_le_bytes());
        assert_eq!(wav[32..34], align.to_le_bytes());
        assert_eq!(wav[40..44], size.to_le_bytes());
        let pcm = &wav[44..];
        assert!(pcm.iter().any(|&b| b != 0));
        assert!(pcm.starts_with(&vec![0; align as usize]));
        assert!(pcm.ends_with(&vec![0; align as usize]));
        if channels == 2 {
            for pair in pcm.chunks_exact(4) {
                let left = i16::from_le_bytes([pair[0], pair[1]]);
                let right = i16::from_le_bytes([pair[2], pair[3]]);
                assert_eq!(left, -right);
            }
        }
    }
    run(&["3", "select", "1", "play"]);
    assert_eq!(
        fs::read(dir.join("echolab-pink-01.wav")).unwrap(),
        fs::read(dir.join("echolab-pink-02.wav")).unwrap()
    );
    fs::remove_dir_all(dir).unwrap();
}
