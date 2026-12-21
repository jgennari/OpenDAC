use std::process::Command;

#[test]
fn device_commands_reject_extra_arguments_before_opening_hid() {
    for args in [
        &["--device", "extra"][..],
        &["--device-log", "extra"],
        &["--device-loader", "extra"],
        &["--device-health", "extra"],
        &["--device-size", "extra"],
        &["--device-dma", "extra"],
        &["--music", "--device-health"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_opendac-sim"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("usage: opendac-sim"));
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
        let output = Command::new(env!("CARGO_BIN_EXE_opendac-sim"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(!output.stderr.is_empty());
    }
}
