//! Assemble the public site from the tested web and player artifacts.

use crate::json::{self, Value};
use crate::nano::require;
use crate::sha256::digest;
use crate::util::{file_name_string, root_dir};
use crate::zip::read_zip;
use std::ffi::OsString;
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

fn checksum_path(archive: &Path) -> PathBuf {
    let mut name = OsString::from(archive.as_os_str());
    name.push(".sha256");
    PathBuf::from(name)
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

pub fn stage(
    version: &str,
    commit: &str,
    web: &Path,
    dist: &Path,
    public: &Path,
    root: &Path,
) -> Result<(), String> {
    require(
        crate::package_player::valid_version(version) && valid_commit(commit),
        "Expected a version tag and full commit SHA",
    )?;
    let stem = format!("opendac-player-{version}");
    let mut archive = dist.join(format!("{stem}.zip"));
    let mut member_names = vec![format!("{stem}.bin")];
    let entries: Vec<String> = fs::read_dir(dist)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    let archive_name = file_name_string(&archive).unwrap_or_default();
    if !entries.contains(&archive_name) {
        archive = dist.join(format!("OpenDAC-player-{version}.zip"));
        member_names = vec!["opendac-player.bin".into(), "player.bin".into()];
    }
    let checksum =
        fs::read_to_string(checksum_path(&archive)).map_err(|error| error.to_string())?;
    let archive_bytes = fs::read(&archive).map_err(|error| error.to_string())?;
    let archive_digest = digest(&archive_bytes);
    let expected_name = file_name_string(&archive).unwrap_or_default();
    let recorded: Vec<&str> = checksum.split_whitespace().collect();
    require(
        recorded == vec![archive_digest.as_str(), expected_name.as_str()],
        "Player archive checksum mismatch",
    )?;
    let entries = read_zip(&archive_bytes)?;
    let members: Vec<_> = entries
        .iter()
        .filter(|entry| member_names.contains(&entry.name))
        .collect();
    require(
        members.len() == 1 && members[0].file_size == 152 * 1024,
        "Expected one 152 KiB Virtual Nano player in the archive",
    )?;
    let rx = members[0].data.clone();
    let manifest = entries
        .iter()
        .find(|entry| entry.name == "latest.json")
        .ok_or("Missing latest.json in player archive")?
        .data
        .clone();
    let notices = entries
        .iter()
        .find(|entry| entry.name == "THIRD_PARTY_NOTICES.md")
        .ok_or("Missing THIRD_PARTY_NOTICES.md in player archive")?
        .data
        .clone();
    require(
        rx.len() == 152 * 1024 && manifest_matches(&manifest, version, commit, &rx),
        "Player bytes, tag or commit do not match the release manifest",
    )?;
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
