use std::{fs, process::Command};

#[test]
fn live_health_rejects_extra_arguments_before_opening_hid() {
    for args in [
        &["--live-health", "extra"][..],
        &["--music", "music", "--live-health"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_echolab-sim"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("usage: echolab-sim"));
    }
}

#[test]
fn live_tone_commands_reject_extra_arguments_before_opening_hid() {
    for mode in ["--live-tone-once", "--live-tone-status"] {
        let output = Command::new(env!("CARGO_BIN_EXE_echolab-sim"))
            .args([mode, "extra"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("usage: echolab-sim --live-log |"));
        assert!(stderr.contains("--live-tone-once | --live-tone-status"));
    }
}

#[test]
fn headless_export_and_legacy_play_are_equivalent() {
    let dir = std::env::temp_dir().join(format!("echolab-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |actions: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_echolab-sim"))
            .current_dir(&dir)
            .args(["--diagnostics", "--oled", "frame.png"])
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

#[test]
fn snapshot_starts_wheel_left_and_rotation_moves_the_red_wheel() {
    let dir = std::env::temp_dir().join(format!("echolab-panel-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    for rotated in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_echolab-sim"));
        cmd.current_dir(&dir).args([
            "--diagnostics",
            "--snapshot",
            "panel.png",
            "4",
            "select",
            "1",
        ]);
        if rotated {
            cmd.arg("rotate");
        }
        let output = cmd.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let panel = tiny_skia::Pixmap::load_png(dir.join("panel.png")).unwrap();
        assert_eq!((panel.width(), panel.height()), (2240, 1032));
        // The closed target selector stays in the same place in both orientations.
        let selector = panel.pixel(440, 78).unwrap();
        assert_eq!(
            (selector.red(), selector.green(), selector.blue()),
            (255, 255, 255)
        );
        // Allow small font and antialiasing differences across platforms.
        let mut red = [0; 2];
        for (i, pixel) in panel.pixels().iter().enumerate() {
            if pixel.red() > 140 && pixel.green() < 95 && pixel.blue() < 95 {
                red[usize::from(i % 2240 >= 1120)] += 1;
            }
        }
        let side = usize::from(rotated);
        assert!(red[side] > 3000 && red[side] > 3 * red[1 - side], "{red:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn bench_simulates_powered_plans_and_reports_teardown_faults() {
    let simulate = |spec: &str, flags: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_echolab-sim"))
            .args(["--bench", "simulate", spec])
            .args(flags)
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
        )
    };
    let (ok, output) = simulate("ms=25;ms=50", &[]);
    assert!(ok, "{output}");
    assert_eq!(output.matches(r#""state":"muted""#).count(), 2);
    assert!(output.contains(r#""status":{"state":"complete","frames":2400"#));

    let (ok, output) = simulate("ms=25;ms=50", &["--shutdown-timeout"]);
    assert!(!ok, "{output}");
    assert_eq!(output.matches(r#""state":"muted""#).count(), 2);
    assert!(output.contains(r#""status":{"state":"fault","frames":2400,"fault":51,"cleanup":26"#));

    let spec = ["ms=25"; 8].join(";");
    let (ok, output) = simulate(&spec, &[]);
    assert!(ok, "{output}");
    assert_eq!(output.matches(r#""state":"muted""#).count(), 7);
    assert!(output.contains(r#""status":{"state":"complete","frames":1200"#));

    let (ok, output) = simulate(&format!("{spec};ms=25"), &[]);
    assert!(ok, "{output}");
    assert!(output.contains(r#""run_id":9"#));
    let (ok, output) = simulate(&format!("{spec};ms=25"), &["--shutdown-timeout"]);
    assert!(!ok, "{output}");
    assert!(!output.contains(r#""run_id":9"#));
}

#[test]
fn headless_boots_into_music_and_browsing_returns_to_the_active_track() {
    let dir = std::env::temp_dir().join(format!("echolab-headless-music-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("A.wav"), []).unwrap();
    fs::write(dir.join("B.wav"), []).unwrap();
    let run = |media: bool, actions: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_echolab-sim"));
        cmd.current_dir(&dir);
        if media {
            cmd.args(["--music", "."]);
        }
        let output = cmd
            .args(["--oled", "frame.png"])
            .args(actions)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        fs::read(dir.join("frame.png")).unwrap()
    };
    let startup = run(false, &[]);
    assert_ne!(startup, run(false, &["back"]));
    assert_eq!(startup, run(false, &["back", "select"]));
    assert_ne!(startup, run(true, &[]));
    let playing = run(true, &["select", "play"]);
    assert_ne!(playing, run(true, &["select", "play", "select"]));
    assert_eq!(playing, run(true, &["select", "play", "select", "play"]));
    assert_ne!(playing, run(true, &["select", "play", "1"]));
    fs::remove_dir_all(dir).unwrap();
}
