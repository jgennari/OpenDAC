//! Assemble the public site from the tested web and player artifacts.

use crate::json::{self, Value};
use crate::nano::{PLAYER_PROFILE, player_rx_limit, require};
use crate::sha256::digest;
use crate::util::root_dir;
use crate::zip::{read_zip, write_zip};
use std::fs;
use std::path::{Path, PathBuf};

pub const ASSETS: &[&str] = &[
    "index.html",
    "style.css",
    "app.js",
    "nano-worker.js",
    "THIRD_PARTY_NOTICES.txt",
    "LIBERATION-FONTS-LICENSE.txt",
    "pkg/echolab_sim.js",
    "pkg/echolab_sim_bg.wasm",
];
pub const MARKER: &str = "<!-- RELEASE_FIRMWARE -->";

pub fn valid_commit(commit: &str) -> bool {
    commit.len() == 40
        && commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn manifest_matches(data: &[u8], version: &str, commit: &str, rx: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let Ok(Value::Object(map)) = json::parse(text) else {
        return false;
    };
    map.len() == 4
        && map.get("version").and_then(Value::as_str) == Some(version)
        && map.get("commit").and_then(Value::as_str) == Some(commit)
        && map.get("sha256").and_then(Value::as_str) == Some(digest(rx).as_str())
        && map.get("size").and_then(Value::as_f64) == Some(rx.len() as f64)
}

struct VerifiedPlayer {
    rx: Vec<u8>,
    manifest: Vec<u8>,
    notices: Vec<u8>,
}

fn verify_player(version: &str, commit: &str, dist: &Path) -> Result<VerifiedPlayer, String> {
    require(
        crate::package_player::valid_version(version) && valid_commit(commit),
        "Expected a version tag and full commit SHA",
    )?;
    let stem = format!("opendac-player-{version}");
    let archive_name = format!("{stem}.zip");
    let checksum_name = format!("{archive_name}.sha256");
    let file_names = fs::read_dir(dist)
        .map_err(|error| format!("{}: {error}", dist.display()))?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    // Check spelling even on case-insensitive filesystems.
    for name in [&archive_name, &checksum_name] {
        if !file_names
            .iter()
            .any(|file_name| file_name == name.as_str())
        {
            return Err(format!("Missing {name} in {}", dist.display()));
        }
    }
    let read = |name: &str| {
        let path = dist.join(name);
        fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))
    };
    let checksum = read(&checksum_name)?;
    let checksum = std::str::from_utf8(&checksum).map_err(|error| error.to_string())?;
    let archive_bytes = read(&archive_name)?;
    let archive_digest = digest(&archive_bytes);
    require(
        checksum
            .split_whitespace()
            .eq([archive_digest.as_str(), archive_name.as_str()]),
        "Player archive checksum mismatch",
    )?;

    let mut entries = read_zip(&archive_bytes)?;
    let binary_name = format!("{stem}.bin");
    let expected_names = [
        binary_name.as_str(),
        "latest.json",
        "README.txt",
        "THIRD_PARTY_NOTICES.md",
        "pvmp3/LICENSE",
        "pvmp3/NOTICE",
    ];
    require(
        entries.len() == expected_names.len()
            && expected_names
                .iter()
                .all(|name| entries.iter().any(|entry| entry.name == *name)),
        "Unexpected player archive members",
    )?;
    // The packager emits deterministic stored ZIPs. Comparing the encoding checks
    // local headers and directory records as well as the decoded member data.
    require(
        write_zip(&entries) == archive_bytes,
        "Invalid player ZIP layout",
    )?;
    let mut take = |name: &str| {
        let entry = entries.iter_mut().find(|entry| entry.name == name).unwrap();
        std::mem::take(&mut entry.data)
    };
    let rx = take(&binary_name);
    let manifest = take("latest.json");
    let notices = take("THIRD_PARTY_NOTICES.md");
    let capacity = player_rx_limit(PLAYER_PROFILE).expect("Virtual Nano player profile");
    require(rx.len() == capacity, "Incorrect Virtual Nano player size")?;
    require(
        manifest_matches(&manifest, version, commit, &rx),
        "Player bytes, tag or commit do not match the release manifest",
    )?;
    Ok(VerifiedPlayer {
        rx,
        manifest,
        notices,
    })
}

pub fn stage(
    version: &str,
    commit: &str,
    web: &Path,
    dist: &Path,
    public: &Path,
    root: &Path,
) -> Result<(), String> {
    let VerifiedPlayer {
        rx,
        manifest,
        notices,
    } = verify_player(version, commit, dist)?;
    let web_notices =
        fs::read(web.join("THIRD_PARTY_NOTICES.txt")).map_err(|error| error.to_string())?;
    require(notices == web_notices, "Web and player notices differ")?;
    let html = fs::read_to_string(web.join("index.html")).map_err(|error| error.to_string())?;
    require(
        html.matches(MARKER).count() == 1,
        "Missing or ambiguous firmware marker",
    )?;
    if public.exists() {
        return Err(format!("{}: file exists", public.display()));
    }
    fs::create_dir_all(public).map_err(|error| error.to_string())?;
    for name in ASSETS {
        let out = public.join(name);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        if *name == "index.html" {
            let content = html.replace(
                MARKER,
                &format!("<meta name=\"opendac-firmware\" content=\"{version}\">"),
            );
            fs::write(&out, content.as_bytes()).map_err(|error| error.to_string())?;
        } else {
            fs::copy(web.join(name), &out).map_err(|error| error.to_string())?;
        }
    }
    fs::copy(root.join("sim/web/_headers"), public.join("_headers"))
        .map_err(|error| error.to_string())?;
    let firmware = public.join("firmware");
    fs::create_dir(&firmware).map_err(|error| error.to_string())?;
    fs::write(firmware.join("latest.json"), &manifest).map_err(|error| error.to_string())?;
    fs::write(firmware.join("player.bin"), &rx).map_err(|error| error.to_string())?;
    Ok(())
}

pub fn cli(args: &[String]) -> i32 {
    let mut positionals = Vec::new();
    let mut web: Option<PathBuf> = None;
    let mut dist: Option<PathBuf> = None;
    let mut public: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--web" || arg == "--dist" || arg == "--public" {
            index += 1;
            let Some(value) = args.get(index) else {
                eprintln!("stage-release: {arg} requires a value");
                return 2;
            };
            match arg.as_str() {
                "--web" => web = Some(PathBuf::from(value)),
                "--dist" => dist = Some(PathBuf::from(value)),
                _ => public = Some(PathBuf::from(value)),
            }
        } else if let Some(value) = arg.strip_prefix("--web=") {
            web = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--dist=") {
            dist = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--public=") {
            public = Some(PathBuf::from(value));
        } else if arg == "-h" || arg == "--help" {
            println!(
                "usage: stage-release <version> <commit> [--web PATH] [--dist PATH] [--public PATH]"
            );
            return 0;
        } else if arg.starts_with('-') {
            eprintln!("stage-release: unknown option {arg}");
            return 2;
        } else {
            positionals.push(arg.clone());
        }
        index += 1;
    }
    if positionals.len() != 2 {
        eprintln!("stage-release: expected version and commit");
        return 2;
    }
    let root = root_dir();
    let web = web.unwrap_or_else(|| root.join("target/web"));
    let dist = dist.unwrap_or_else(|| root.join("target/dist"));
    let public = public.unwrap_or_else(|| root.join("target/opendac-release"));
    if let Err(error) = stage(
        &positionals[0],
        &positionals[1],
        &web,
        &dist,
        &public,
        &root,
    ) {
        eprintln!("{error}");
        return 1;
    }
    0
}

pub fn verify_cli(args: &[String]) -> i32 {
    let mut positionals = Vec::new();
    let mut dist = None;
    let mut output = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(flag, value)| (flag, Some(value)));
        let destination = match flag {
            "--dist" => &mut dist,
            "--output" => &mut output,
            "-h" | "--help" => {
                println!("usage: verify-player <version> <commit> [--dist PATH] [--output PATH]");
                return 0;
            }
            _ if arg.starts_with('-') => {
                eprintln!("verify-player: unknown option {arg}");
                return 2;
            }
            _ => {
                positionals.push(arg);
                continue;
            }
        };
        let Some(value) = inline.or_else(|| args.next()) else {
            eprintln!("verify-player: {flag} requires a value");
            return 2;
        };
        *destination = Some(PathBuf::from(value));
    }
    let [version, commit] = positionals.as_slice() else {
        eprintln!("verify-player: expected version and commit");
        return 2;
    };
    let dist = dist.unwrap_or_else(|| root_dir().join("target/dist"));
    let result = verify_player(version, commit, &dist).and_then(|player| {
        if let Some(path) = output {
            fs::write(&path, player.rx).map_err(|error| format!("{}: {error}", path.display()))?;
        }
        Ok(())
    });
    if let Err(error) = result {
        eprintln!("verify-player: {error}");
        return 1;
    }
    0
}
