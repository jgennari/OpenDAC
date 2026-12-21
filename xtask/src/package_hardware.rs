//! Verify and publish the hardware player ELF and its slot image.

use crate::nano::{HARDWARE_PLAYER_PROFILE, SLOT, elf_rx, pack, reference, require, verify};
use crate::sha256::digest;
use crate::util::{absolute_lexical, read_bounded, root_dir, unique_temp_dir};
use std::fs;
use std::path::{Path, PathBuf};

pub const ARTIFACT_NAME: &str = "opendac-hardware";
pub const DEVICE_IDENTITIES: &[(&str, &str)] =
    &[("OpenDAC", "OpenDAC Live"), ("EchoLab", "EchoLab Live")];

fn descriptor(value: &str) -> Vec<u8> {
    let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = Vec::with_capacity(encoded.len() + 2);
    out.push((encoded.len() + 2) as u8);
    out.push(3);
    out.extend_from_slice(&encoded);
    out
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

pub fn has_device_descriptors(image: &[u8]) -> bool {
    let manufacturers: Vec<&str> = DEVICE_IDENTITIES
        .iter()
        .filter(|(name, _)| contains(image, &descriptor(name)))
        .map(|(name, _)| *name)
        .collect();
    let products: Vec<&str> = DEVICE_IDENTITIES
        .iter()
        .filter(|(_, name)| contains(image, &descriptor(name)))
        .map(|(_, name)| *name)
        .collect();
    manufacturers.len() == 1
        && products.len() == 1
        && DEVICE_IDENTITIES.contains(&(manufacturers[0], products[0]))
}

#[cfg(unix)]
fn lock_directory(directory: &Path) -> Result<fs::File, String> {
    use std::ffi::c_int;
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn flock(fd: c_int, operation: c_int) -> c_int;
    }
    let file = fs::File::open(directory).map_err(|error| error.to_string())?;
    let status = unsafe { flock(file.as_raw_fd(), 2) };
    if status != 0 {
        return Err(format!(
            "could not lock {}: {}",
            directory.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(file)
}

#[cfg(not(unix))]
fn lock_directory(directory: &Path) -> Result<fs::File, String> {
    fs::File::open(directory).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        fs::remove_file(destination).map_err(|error| error.to_string())?;
    }
    fs::rename(source, destination).map_err(|error| format!("{}: {error}", destination.display()))
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    fs::rename(source, destination).map_err(|error| format!("{}: {error}", destination.display()))
}

pub fn package(elf: &Path, output_dir: &Path, root: &Path) -> Result<PathBuf, String> {
    let profile = HARDWARE_PLAYER_PROFILE;
    let backup_text = read_bounded(&root.join("target/usb/backup-path"), 4096)?;
    let backup = PathBuf::from(
        String::from_utf8(backup_text)
            .map_err(|error| error.to_string())?
            .trim(),
    );
    require(backup.is_absolute(), "expected absolute backup directory")?;
    let reference_slot = read_bounded(&backup.join("slot-0.bin"), SLOT)?;
    println!("{}", reference(&reference_slot)?);

    let raw = read_bounded(elf, 32 << 20)?;
    let rx = elf_rx(&raw, profile)?;
    let slot = pack(&rx, profile)?;
    let rx = verify(&slot, &raw, profile)?;
    require(has_device_descriptors(&rx), "missing USB control identity")?;

    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let deploy = absolute_lexical(output_dir, &cwd);
    fs::create_dir_all(&deploy).map_err(|error| error.to_string())?;
    let files = [
        (format!("{ARTIFACT_NAME}.elf"), raw),
        (format!("{ARTIFACT_NAME}.candidate"), slot),
    ];
    let temporary = unique_temp_dir(&deploy, ".package-hardware-")?;
    let result = (|| -> Result<(), String> {
        for (name, data) in &files {
            fs::write(temporary.join(name), data).map_err(|error| error.to_string())?;
        }
        let _lock = lock_directory(&deploy)?;
        for (name, _) in &files {
            replace_file(&temporary.join(name), &deploy.join(name))?;
        }
        for (name, data) in &files {
            let path = deploy.join(name);
            let bytes = fs::read(&path).map_err(|error| error.to_string())?;
            let digest_hex = digest(&bytes);
            require(
                digest_hex == digest(data),
                &format!("{}: SHA-256 mismatch", path.display()),
            )?;
            let display = match path.strip_prefix(root) {
                Ok(relative) => relative.to_path_buf(),
                Err(_) => path.clone(),
            };
            println!(
                "{} bytes={} sha256={digest_hex}",
                display.display(),
                data.len()
            );
        }
        Ok(())
    })();
    let cleanup = fs::remove_dir_all(&temporary);
    result?;
    cleanup.map_err(|error| error.to_string())?;
    Ok(deploy)
}

pub fn cli(args: &[String]) -> i32 {
    let mut elf: Option<String> = None;
    let mut profile = HARDWARE_PLAYER_PROFILE.to_string();
    let mut output_dir: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--profile" || arg.starts_with("--profile=") {
            let value = if let Some(value) = arg.strip_prefix("--profile=") {
                value.to_string()
            } else {
                index += 1;
                match args.get(index) {
                    Some(value) => value.clone(),
                    None => {
                        eprintln!("package-hardware: --profile requires a value");
                        return 2;
                    }
                }
            };
            profile = value;
        } else if arg == "--output-dir" || arg.starts_with("--output-dir=") {
            let value = if let Some(value) = arg.strip_prefix("--output-dir=") {
                value.to_string()
            } else {
                index += 1;
                match args.get(index) {
                    Some(value) => value.clone(),
                    None => {
                        eprintln!("package-hardware: --output-dir requires a value");
                        return 2;
                    }
                }
            };
            output_dir = Some(PathBuf::from(value));
        } else if arg == "-h" || arg == "--help" {
            println!("usage: package-hardware <elf> [--profile hardware] [--output-dir PATH]");
            return 0;
        } else if arg.starts_with('-') {
            eprintln!("package-hardware: unknown option {arg}");
            return 2;
        } else if elf.is_none() {
            elf = Some(arg.clone());
        } else {
            eprintln!("package-hardware: unexpected argument {arg}");
            return 2;
        }
        index += 1;
    }
    if profile != HARDWARE_PLAYER_PROFILE {
        eprintln!("package-hardware failed: unknown profile");
        return 1;
    }
    let Some(elf) = elf else {
        eprintln!("package-hardware failed: missing elf");
        return 1;
    };
    let root = root_dir();
    let output_dir = output_dir.unwrap_or_else(|| root.join("target/deploy"));
    if let Err(error) = package(Path::new(&elf), &output_dir, &root) {
        eprintln!("package-hardware failed: {error}");
        return 1;
    }
    0
}
