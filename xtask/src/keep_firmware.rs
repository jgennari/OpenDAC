//! Retain each distinct linked player payload for the local emulator picker.

use crate::nano::{PLAYER_PROFILE, elf_rx, require};
use crate::sha256::digest;
use crate::util::{read_bounded, resolve_path, root_dir};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn keep_rx(profile: &str, rx: &[u8], folder: &Path) -> Result<PathBuf, String> {
    let digest_hex = digest(rx);
    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let path = folder.join(format!("{profile}-{}.bin", &digest_hex[..16]));
    match OpenOptions::new().create_new(true).write(true).open(&path) {
        Ok(mut file) => {
            file.write_all(rx)
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing = fs::read(&path).map_err(|error| error.to_string())?;
            if existing != rx {
                return Err(format!(
                    "Different firmware already exists at {}",
                    path.display()
                ));
            }
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    Ok(path)
}

pub fn keep(profile: &str, elf: &Path) -> Result<PathBuf, String> {
    require(
        profile == PLAYER_PROFILE,
        "keep-firmware requires the virtual profile",
    )?;
    let raw = read_bounded(elf, 32 << 20)?;
    let rx = elf_rx(&raw, profile)?;
    let root = resolve_path(&root_dir());
    let folder = match std::env::var_os("ECHOLAB_FIRMWARE_DIR") {
        Some(value) => resolve_path(Path::new(&value)),
        None => resolve_path(&root.join("target/firmware")),
    };
    keep_rx(profile, &rx, &folder)
}

pub fn display_path(path: &Path) -> String {
    let root = resolve_path(&root_dir());
    match path.strip_prefix(&root) {
        Ok(relative) => relative.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

pub fn cli(args: &[String]) -> i32 {
    match args {
        [arg] if arg == "-h" || arg == "--help" => {
            println!("usage: keep-firmware virtual <elf>");
            0
        }
        [profile, elf] => match keep(profile, Path::new(elf)) {
            Ok(path) => {
                println!("Virtual Nano: {}", display_path(&path));
                0
            }
            Err(error) => {
                eprintln!("{error}");
                1
            }
        },
        [] => {
            eprintln!("keep-firmware: missing profile and elf");
            2
        }
        [_] => {
            eprintln!("keep-firmware: missing elf");
            2
        }
        _ => {
            eprintln!("keep-firmware: unexpected argument");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unique_temp_dir;

    #[test]
    fn keeps_distinct_firmware_and_rejects_conflicts() {
        let folder = unique_temp_dir(&std::env::temp_dir(), "keep-firmware-").unwrap();
        let rx = b"firmware bytes";
        let path = keep_rx(PLAYER_PROFILE, rx, &folder).unwrap();
        assert_eq!(fs::read(&path).unwrap(), rx);
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("virtual-")
        );
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with(".bin")
        );
        assert_eq!(keep_rx(PLAYER_PROFILE, rx, &folder).unwrap(), path);

        fs::write(&path, b"different").unwrap();
        let error = keep_rx(PLAYER_PROFILE, rx, &folder).unwrap_err();
        assert!(
            error.contains("Different firmware already exists"),
            "{error}"
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn displays_paths_inside_and_outside_root() {
        let root = resolve_path(&root_dir());
        let inside = root.join("target/firmware/test.bin");
        assert_eq!(display_path(&inside), "target/firmware/test.bin");
        let outside = std::env::temp_dir().join("outside.bin");
        assert_eq!(display_path(&outside), outside.display().to_string());
    }
}
