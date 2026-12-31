//! Package the verified OpenDAC player build for Virtual Nano.

use crate::json::quote;
use crate::nano::{PLAYER_PROFILE, elf_rx, player_rx_limit, require};
use crate::sha256::digest;
use crate::util::{read_bounded, root_dir, unique_temp_dir};
use crate::zip::{ZipEntry, write_zip};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REGULAR_FILE_MODE: u32 = 0o100644;

pub const README: &str = r#"OpenDAC Player

Extract {binary} and load it in the OpenDAC emulator. In the desktop emulator,
drag {binary} onto the window or launch the emulator with --firmware {binary}.
Under Firmware below the browser emulator, choose Import…, select {binary}, and
click Run.

This is the raw Cortex-M3 player binary for the emulator. Keep {binary} off
physical devices until v1.0.0 hardware qualification is complete. Flashing can
leave a device unusable.

latest.json records the release tag, source commit, SHA-256 digest and byte
length of {binary}. The separate .zip.sha256 checks the whole ZIP archive.
See THIRD_PARTY_NOTICES.md and pvmp3/ for third-party license notices.
"#;

pub fn valid_version(version: &str) -> bool {
    let Some(rest) = version.strip_prefix('v') else {
        return false;
    };
    let parts: Vec<&str> = rest.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if destination.exists() {
        fs::remove_file(destination).map_err(|error| error.to_string())?;
    }
    fs::rename(source, destination).map_err(|error| format!("{}: {error}", destination.display()))
}

pub fn package_rx(
    version: &str,
    rx: &[u8],
    commit: &str,
    dist: &Path,
    root: &Path,
) -> Result<PathBuf, String> {
    require(
        Some(rx.len()) == player_rx_limit(PLAYER_PROFILE),
        "expected player RX size",
    )?;
    let metadata = format!(
        "{{\n  \"version\": {},\n  \"commit\": {},\n  \"sha256\": {},\n  \"size\": {}\n}}\n",
        quote(version),
        quote(commit),
        quote(&digest(rx)),
        rx.len()
    );
    let stem = format!("opendac-player-{version}");
    let archive = format!("{stem}.zip");
    let binary = format!("{stem}.bin");
    let checksum = format!("{archive}.sha256");
    fs::create_dir_all(dist).map_err(|error| format!("{}: {error}", dist.display()))?;
    let temporary = unique_temp_dir(dist, ".player-")?;
    let result = (|| -> Result<(), String> {
        let staging = temporary.as_path();
        let readme = README.replace("{binary}", &binary);
        let entries = vec![
            ZipEntry {
                name: binary.clone(),
                data: rx.to_vec(),
                mode: REGULAR_FILE_MODE,
                file_size: rx.len() as u32,
            },
            ZipEntry {
                name: "latest.json".into(),
                data: metadata.as_bytes().to_vec(),
                mode: REGULAR_FILE_MODE,
                file_size: metadata.len() as u32,
            },
            ZipEntry {
                name: "README.txt".into(),
                data: readme.as_bytes().to_vec(),
                mode: REGULAR_FILE_MODE,
                file_size: readme.len() as u32,
            },
            ZipEntry {
                name: "THIRD_PARTY_NOTICES.md".into(),
                data: fs::read(root.join("THIRD_PARTY_NOTICES.md")).map_err(|e| e.to_string())?,
                mode: REGULAR_FILE_MODE,
                file_size: 0,
            },
            ZipEntry {
                name: "pvmp3/LICENSE".into(),
                data: fs::read(root.join("board/vendor/pvmp3/LICENSE"))
                    .map_err(|e| e.to_string())?,
                mode: REGULAR_FILE_MODE,
                file_size: 0,
            },
            ZipEntry {
                name: "pvmp3/NOTICE".into(),
                data: fs::read(root.join("board/vendor/pvmp3/NOTICE"))
                    .map_err(|e| e.to_string())?,
                mode: REGULAR_FILE_MODE,
                file_size: 0,
            },
        ];
        let entries: Vec<ZipEntry> = entries
            .into_iter()
            .map(|mut entry| {
                entry.file_size = entry.data.len() as u32;
                entry
            })
            .collect();
        let archive_bytes = write_zip(&entries);
        let archive_path = staging.join(&archive);
        fs::write(&archive_path, &archive_bytes).map_err(|e| e.to_string())?;
        let digest_hex = digest(&archive_bytes);
        let checksum_bytes = format!("{digest_hex}  {archive}\n");
        let checksum_path = staging.join(&checksum);
        fs::write(&checksum_path, checksum_bytes.as_bytes()).map_err(|e| e.to_string())?;
        replace_file(&archive_path, &dist.join(&archive))?;
        replace_file(&checksum_path, &dist.join(&checksum))?;
        Ok(())
    })();
    let cleanup = fs::remove_dir_all(&temporary);
    result?;
    cleanup.map_err(|error| error.to_string())?;
    println!(
        "{} RX bytes={} sha256={}",
        dist.join(&archive).display(),
        rx.len(),
        digest(rx)
    );
    Ok(dist.join(&archive))
}

pub fn package(version: &str, elf: &Path, dist: &Path, root: &Path) -> Result<PathBuf, String> {
    let raw = read_bounded(elf, 32 << 20)?;
    let rx = elf_rx(&raw, PLAYER_PROFILE)?;
    crate::nano::require(
        crate::split::module(&raw)?.is_none(),
        "raw player export would omit the split decoder",
    )?;
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "git rev-parse HEAD failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    package_rx(version, &rx, &commit, dist, root)
}

pub fn cli(args: &[String]) -> i32 {
    let mut version: Option<String> = None;
    let mut elf: Option<PathBuf> = None;
    let mut dist: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--elf" || arg == "--dist" {
            index += 1;
            let Some(value) = args.get(index) else {
                eprintln!("package-player: {arg} requires a value");
                return 2;
            };
            if arg == "--elf" {
                elf = Some(PathBuf::from(value));
            } else {
                dist = Some(PathBuf::from(value));
            }
        } else if let Some(value) = arg.strip_prefix("--elf=") {
            elf = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--dist=") {
            dist = Some(PathBuf::from(value));
        } else if arg == "-h" || arg == "--help" {
            println!("usage: package-player <version> [--elf PATH] [--dist PATH]");
            return 0;
        } else if arg.starts_with('-') {
            eprintln!("package-player: unknown option {arg}");
            return 2;
        } else if version.is_none() {
            version = Some(arg.clone());
        } else {
            eprintln!("package-player: unexpected argument {arg}");
            return 2;
        }
        index += 1;
    }
    let Some(version) = version else {
        eprintln!("package-player: missing version");
        return 2;
    };
    if !valid_version(&version) {
        eprintln!("package-player: expected vMAJOR.MINOR.PATCH");
        return 2;
    }
    let root = root_dir();
    let elf = elf.unwrap_or_else(|| crate::player::default_elf(&root));
    let dist = dist.unwrap_or_else(|| root.join("target/dist"));
    if let Err(error) = package(&version, &elf, &dist, &root) {
        eprintln!("Player packaging failed: {error}");
        return 1;
    }
    0
}
