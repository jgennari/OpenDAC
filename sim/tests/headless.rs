use std::process::Command;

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
fn emulator_commands_require_firmware() {
    for args in [
        &["--firmware"][..],
        &["--oled", "frame.png"],
        &["--snapshot", "panel.png"],
        &["--diagnostics"],
        &["--music", "music"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_echolab-sim"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(!output.stderr.is_empty());
    }
}
