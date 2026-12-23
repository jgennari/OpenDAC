//! CLI behavior that can be tested without a cross compiler or saved firmware.

use std::path::Path;
use std::process::{Command, Output};

fn player(args: &[&str], target_dir: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opendac-xtask"));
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
fn path_uses_the_same_default_as_rust_consumers() {
    use opendac_xtask::player::default_elf;
    let root = opendac_xtask::util::root_dir();
    let expected = default_elf(&root);
    assert!(expected.starts_with(root.join("target/player")));
    assert_path(player(&["path"], None), &expected);
}

#[test]
fn private_variants_do_not_share_the_standard_linked_elf() {
    let target = opendac_xtask::util::root_dir().join("target/override directory");

    let suffix = Path::new("thumbv7m-none-eabi")
        .join("release")
        .join("player");
    assert_path(
        player(&["path"], Some("target/override directory")),
        &target.join(&suffix),
    );
    assert_path(
        player(
            &["path", "--ram-observe"],
            Some("target/override directory"),
        ),
        &target.join("ram-observe").join(&suffix),
    );
    assert_eq!(
        player(&["build", "--ram-observe", "--bench-gain"], None)
            .status
            .code(),
        Some(2)
    );
    assert_path(
        player(
            &["path", "--ram-pattern"],
            Some("target/override directory"),
        ),
        &target.join("ram-pattern").join(&suffix),
    );
    assert_path(
        player(&["path", "--bench-gain"], Some("target/override directory")),
        &target.join("bench-gain").join(suffix),
    );
}

#[test]
fn rejects_removed_target_subcommands() {
    for args in [
        &["virtual", "build"][..],
        &["hardware", "build"][..],
        &["build", "--elf-only"],
    ] {
        let output = player(args, None);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}
