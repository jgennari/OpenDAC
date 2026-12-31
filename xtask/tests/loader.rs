//! CLI validation and optional end-to-end replay against local fixtures.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use opendac::nano_layout::{COMPANION_BYTES, PROFILE};
use opendac_xtask::util::unique_temp_dir;

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_opendac-xtask"))
        .arg("verify-loader")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn usage_and_invalid_elf() {
    assert!(run(&["--help"]).status.success());
    for args in [
        vec![],
        vec!["--data", "."],
        vec!["--elf"],
        vec!["--elf", "first", "--elf", "second"],
        vec!["--elf", "first", "--unknown", "second"],
    ] {
        assert_eq!(run(&args).status.code(), Some(2), "{args:?}");
    }
    let folder = unique_temp_dir(&std::env::temp_dir(), "verify-loader-test").unwrap();
    let elf = folder.join("invalid.elf");
    let missing = folder.join("data");
    fs::write(&elf, b"invalid ELF").unwrap();
    let result = run(&[
        "--elf",
        elf.to_str().unwrap(),
        "--data",
        missing.to_str().unwrap(),
    ]);
    fs::remove_dir_all(folder).unwrap();
    assert_eq!(result.status.code(), Some(1));
}

#[test]
#[ignore = "requires saved private Loader files, backup and linked native ELF"]
fn saved_loader_references() {
    let elf = std::env::var("OPENDAC_LOADER_TEST_ELF").unwrap();
    let data = std::env::var("OPENDAC_LOADER_TEST_DATA").unwrap();
    let result = run(&["--elf", &elf, "--data", &data]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = String::from_utf8(result.stdout).unwrap();
    let directory = Path::new(&data).join("ref");
    let refs = fs::read_dir(directory).unwrap().filter_map(|entry| {
        let name = entry.unwrap().file_name();
        let name = name.as_encoded_bytes();
        (name.starts_with(b"NANO_") && name.ends_with(b".img.raw"))
            .then(|| String::from_utf8(name.to_vec()).unwrap())
    });
    let mut count = 0;
    for name in refs {
        count += 1;
        assert!(output.contains(&format!("{name} installed PC=0x03058940 SP=0x03004000 VTOR=0x03004000 RX=157412 sectors=341 lengths=[512, 512, 512, 157412, 7532, 5852, 128, 0, 0]")));
        // This result follows the resident and companion handoff checks and
        // their comparison with the unified slot's read trace.
        let split = format!("{name} {PROFILE} split handoff, {COMPANION_BYTES} companion bytes");
        assert!(output.lines().any(|line| line.ends_with(&split)));
        assert!(output.contains(&format!(
            "{name} legacy destination, signature and mirror checks passed"
        )));
    }
    assert!(count > 0);
}

#[test]
#[ignore = "requires a linked native ELF and a saved Loader file"]
fn private_fixture_exit_codes() {
    let elf = std::env::var("OPENDAC_LOADER_TEST_ELF").unwrap();
    let data = std::env::var("OPENDAC_LOADER_TEST_DATA").unwrap();
    let original = fs::read_dir(Path::new(&data).join("ref"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            let name = path.file_name().unwrap().as_encoded_bytes();
            name.starts_with(b"NANO_") && name.ends_with(b".img.raw")
        })
        .unwrap();
    let temp = unique_temp_dir(&std::env::temp_dir(), "verify-loader-fixtures").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let ref_dir = temp.join("ref");
    let usb = temp.join("usb");
    let backup = temp.join("backup");
    let pointer = usb.join("backup-path");
    let raw = ref_dir.join("NANO_test.img.raw");
    let secondary = ref_dir.join("NANO_z_bad.img.raw");
    let verify = || run(&["--elf", &elf, "--data", temp.to_str().unwrap()]);

    let missing_directory = verify();
    fs::create_dir(&ref_dir).unwrap();
    let missing_loader = verify();
    fs::write(&raw, [0; 18432]).unwrap();
    let bad_loader = verify();
    fs::copy(original, &raw).unwrap();
    let missing_pointer = verify();
    fs::write(&secondary, b"bad second loader").unwrap();
    let bad_secondary = verify();
    fs::remove_file(secondary).unwrap();
    fs::create_dir(&usb).unwrap();
    fs::write(&pointer, b"relative/backup\n").unwrap();
    let bad_pointer = verify();
    fs::write(&pointer, format!("{}\n", backup.display())).unwrap();
    fs::create_dir(&backup).unwrap();
    let missing_backup = verify();
    fs::write(backup.join("slot-0.bin"), b"bad backup").unwrap();
    let bad_backup = verify();
    #[cfg(unix)]
    let symlink_loader = {
        fs::remove_file(&raw).unwrap();
        std::os::unix::fs::symlink(temp.join("missing"), raw).unwrap();
        verify()
    };
    fs::remove_dir_all(temp).unwrap();

    for result in [
        missing_directory,
        missing_loader,
        missing_pointer,
        missing_backup,
    ] {
        assert_eq!(result.status.code(), Some(77));
    }
    for result in [bad_loader, bad_secondary, bad_pointer, bad_backup] {
        assert_eq!(result.status.code(), Some(1));
    }
    #[cfg(unix)]
    assert_eq!(symlink_loader.status.code(), Some(1));
}
