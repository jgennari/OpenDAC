//! CLI behavior that can be tested without a cross compiler or saved firmware.

use std::path::Path;
use std::process::{Command, Output};

fn player(args: &[&str], target_dir: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_echolab-xtask"));
    command
        .arg("player")
        .args(args)
        .env_remove("CARGO_TARGET_DIR");
    if let Some(dir) = target_dir {
        command.env("CARGO_TARGET_DIR", dir);
    }
    command.output().unwrap()
}

fn assert_path(output: Output, expected: &Path) {
    assert!(output.status.success(), "{:?}", output.stderr);
    let display = String::from_utf8(output.stdout).unwrap();
    assert_eq!(Path::new(display.trim_end()), expected);
}

#[test]
fn paths_use_the_same_defaults_as_rust_consumers() {
    use echolab_xtask::player::Target;
    let root = echolab_xtask::util::root_dir();
    for (target, name) in [(Target::Virtual, "virtual"), (Target::Hardware, "hardware")] {
        let expected = target.default_elf(&root);
        assert!(expected.starts_with(root.join("target/player").join(name)));
        assert_path(player(&[name, "path"], None), &expected);
    }
}

#[test]
fn bench_gain_does_not_share_the_standard_linked_elf() {
    let target = echolab_xtask::util::root_dir().join("target/override directory");
    let suffix = Path::new("thumbv7m-none-eabi").join("release").join("menu");
    assert_path(
        player(&["hardware", "path"], Some("target/override directory")),
        &target.join(&suffix),
    );
    assert_path(
        player(
            &["hardware", "path", "--bench-gain"],
            Some("target/override directory"),
        ),
        &target.join("bench-gain").join(suffix),
    );
}

#[test]
fn rejects_hardware_only_actions_for_virtual() {
    for args in [
        &["virtual", "bench-check"][..],
        &["virtual", "build", "--bench-gain"],
        &["virtual", "check", "--elf-only"],
    ] {
        let output = player(args, None);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}
