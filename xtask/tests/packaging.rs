//! Release packaging, staging, and manifest checks.

use echolab_xtask::json;
use echolab_xtask::live_package::{LIVE_IDENTITIES, has_live_descriptors};
use echolab_xtask::manifest::{ManifestOptions, iso_time, write_manifest};
use echolab_xtask::package_player::{README, package_rx};
use echolab_xtask::package_simulator::package_with;
use echolab_xtask::sha256::digest;
use echolab_xtask::stage_release::{ASSETS, MARKER, stage};
use echolab_xtask::zip::{ZipEntry, inflate, read_zip, write_zip};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const VERSION: &str = "v0.2.5";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PLAYER: &str = "opendac-player-v0.2.5";

fn temp_root(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("echolab-xtask-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn checksum_file(dist: &Path, archive: &str) -> String {
    fs::read_to_string(dist.join(format!("{archive}.sha256"))).unwrap()
}

fn assert_checksum(dist: &Path, archive: &str) {
    let data = fs::read(dist.join(archive)).unwrap();
    assert_eq!(
        checksum_file(dist, archive),
        format!("{}  {archive}\n", digest(&data))
    );
}

#[test]
fn player_and_legacy_staging() {
    let root = temp_root("staging");
    let repo = echolab_xtask::util::root_dir();
    let dist = root.join("dist");
    let web = root.join("web");
    let public = root.join("site");
    let rx = vec![0xaa; 152 * 1024];
    package_rx(VERSION, &rx, COMMIT, &dist, &repo).unwrap();
    let archive = format!("{PLAYER}.zip");
    assert_checksum(&dist, &archive);
    let entries = read_zip(&fs::read(dist.join(&archive)).unwrap()).unwrap();
    let files: BTreeMap<String, Vec<u8>> = entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.data.clone()))
        .collect();
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            format!("{PLAYER}.bin"),
            "latest.json".into(),
            "README.txt".into(),
            "THIRD_PARTY_NOTICES.md".into(),
            "pvmp3/LICENSE".into(),
            "pvmp3/NOTICE".into(),
        ]
    );
    assert_eq!(files[&format!("{PLAYER}.bin")], rx);
    assert!(!files.contains_key("player.bin"));
    assert!(
        String::from_utf8(files["README.txt"].clone())
            .unwrap()
            .contains(&format!("{PLAYER}.bin"))
    );
    assert_eq!(
        files["THIRD_PARTY_NOTICES.md"],
        fs::read(repo.join("THIRD_PARTY_NOTICES.md")).unwrap()
    );
    let metadata = json::parse(std::str::from_utf8(&files["latest.json"]).unwrap()).unwrap();
    assert_eq!(metadata.get("version").unwrap().as_str(), Some(VERSION));
    assert_eq!(metadata.get("commit").unwrap().as_str(), Some(COMMIT));
    assert_eq!(
        metadata.get("size").unwrap().as_f64(),
        Some(rx.len() as f64)
    );
    assert_eq!(
        metadata.get("sha256").unwrap().as_str(),
        Some(digest(&rx).as_str())
    );
    assert_eq!(
        fs::read_to_string(dist.join(format!("{archive}.sha256"))).unwrap(),
        format!(
            "{}  {archive}\n",
            digest(&fs::read(dist.join(&archive)).unwrap())
        )
    );

    for name in ASSETS {
        let asset = web.join(name);
        fs::create_dir_all(asset.parent().unwrap()).unwrap();
        let data = match *name {
            "index.html" => MARKER.as_bytes().to_vec(),
            "THIRD_PARTY_NOTICES.txt" => files["THIRD_PARTY_NOTICES.md"].clone(),
            _ => b"web fixture".to_vec(),
        };
        fs::write(asset, data).unwrap();
    }
    stage(VERSION, COMMIT, &web, &dist, &public, &repo).unwrap();
    assert_eq!(fs::read(public.join("firmware/player.bin")).unwrap(), rx);
    assert_eq!(
        fs::read(public.join("firmware/latest.json")).unwrap(),
        files["latest.json"]
    );
    assert!(
        fs::read_to_string(public.join("index.html"))
            .unwrap()
            .contains(&format!("content=\"{VERSION}\""))
    );

    fs::write(dist.join(format!("{PLAYER}.zip.sha256")), "invalid\n").unwrap();
    let error = stage(VERSION, COMMIT, &web, &dist, &root.join("invalid"), &repo).unwrap_err();
    assert!(error.contains("checksum"), "{error}");
    fs::remove_file(dist.join(format!("{PLAYER}.zip.sha256"))).unwrap();
    fs::remove_file(dist.join(&archive)).unwrap();

    for member in ["player.bin", "opendac-player.bin"] {
        let legacy = format!("OpenDAC-player-{VERSION}.zip");
        let entries: Vec<ZipEntry> = files
            .iter()
            .map(|(name, data)| ZipEntry {
                name: if name == &format!("{PLAYER}.bin") {
                    member.to_string()
                } else {
                    name.clone()
                },
                data: data.clone(),
                mode: 0,
                file_size: data.len() as u32,
            })
            .collect();
        let bytes = write_zip(&entries);
        fs::write(dist.join(&legacy), &bytes).unwrap();
        fs::write(
            dist.join(format!("{legacy}.sha256")),
            format!("{}  {legacy}\n", digest(&bytes)),
        )
        .unwrap();
        let public = root.join(member);
        stage(VERSION, COMMIT, &web, &dist, &public, &repo).unwrap();
        assert_eq!(fs::read(public.join("firmware/player.bin")).unwrap(), rx);
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn linux_and_windows_simulator_names() {
    let root = temp_root("simulator");
    let repo = echolab_xtask::util::root_dir();
    let dist = root.join("dist");
    let target = root.join("cargo");
    fs::create_dir_all(target.join("release")).unwrap();
    for (system, machine, suffix, extension, executable_mode) in [
        ("Linux", "x86_64", "", ".tar.gz", true),
        ("Windows", "AMD64", ".exe", ".zip", false),
    ] {
        let fixture = target.join(format!("release/echolab-sim{suffix}"));
        fs::write(&fixture, b"simulator fixture").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fixture, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut calls: Vec<(String, Vec<String>)> = Vec::new();
        let mut runner =
            |program: &str, args: &[std::ffi::OsString], _envs: &[(String, String)]| {
                let recorded: Vec<String> = args
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect();
                calls.push((program.to_string(), recorded.clone()));
                if program.ends_with("echolab-sim") || program.ends_with("echolab-sim.exe") {
                    assert_eq!(recorded, vec!["--help".to_string()]);
                }
                Ok(String::new())
            };
        package_with(VERSION, &dist, &repo, system, machine, &target, &mut runner).unwrap();
        assert!(
            calls
                .iter()
                .any(|(program, args)| program == "cargo" && args[0] == "build")
        );
        assert!(
            calls.iter().any(|(program, args)| {
                program != "cargo" && args == &vec!["--help".to_string()]
            })
        );
        let stem = format!(
            "opendac-simulator-{}-x86_64-{VERSION}",
            system.to_lowercase()
        );
        let archive = format!("{stem}{extension}");
        assert_checksum(&dist, &archive);
        if system == "Linux" {
            let gzip = fs::read(dist.join(&archive)).unwrap();
            assert_eq!(&gzip[..3], &[0x1f, 0x8b, 8]);
            let tar = inflate(&gzip[10..gzip.len() - 8]).unwrap();
            let mut offset = 0;
            let mut found = false;
            while offset + 512 <= tar.len() {
                let header = &tar[offset..offset + 512];
                if header.iter().all(|&byte| byte == 0) {
                    break;
                }
                let name = String::from_utf8_lossy(&header[..100])
                    .trim_end_matches('\0')
                    .to_string();
                let size_text = String::from_utf8_lossy(&header[124..136])
                    .trim_end_matches(['\0', ' '])
                    .to_string();
                let size = usize::from_str_radix(size_text.trim(), 8).unwrap();
                let mode = u32::from_str_radix(
                    String::from_utf8_lossy(&header[100..108])
                        .trim_end_matches(['\0', ' '])
                        .trim(),
                    8,
                )
                .unwrap();
                offset += 512;
                if name == format!("{stem}/{stem}") {
                    found = true;
                    assert_eq!(&tar[offset..offset + size], b"simulator fixture");
                    #[cfg(unix)]
                    assert!(mode & 0o111 != 0);
                }
                offset += size.div_ceil(512) * 512;
            }
            assert!(found);
        } else {
            let entries = read_zip(&fs::read(dist.join(&archive)).unwrap()).unwrap();
            let entry = entries
                .iter()
                .find(|entry| entry.name == format!("{stem}/{stem}.exe"))
                .unwrap();
            assert_eq!(entry.data, b"simulator fixture");
        }
        let _ = executable_mode;
        let _ = fs::remove_file(&fixture);
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn local_dist_manifest() {
    let root = temp_root("manifest");
    let tree = root.join("bundle");
    fs::create_dir_all(tree.join("firmware")).unwrap();
    let rx = vec![0xaa; 152 * 1024];
    fs::write(tree.join("firmware/player.bin"), &rx).unwrap();
    fs::create_dir_all(tree.join("web/pkg")).unwrap();
    fs::write(tree.join("web/pkg/app.wasm"), b"wasm fixture").unwrap();
    let steps = root.join("steps.tsv");
    fs::write(
        &steps,
        "web\tpassed\t2.5\nhardware-candidate\tskipped\t0\tlocal reference files unavailable\n",
    )
    .unwrap();
    let checks = root.join("checks.tsv");
    fs::write(&checks, "hardware-memory\tpassed\t4\n").unwrap();
    let options = ManifestOptions {
        version: "v0.0.0",
        commit: COMMIT,
        dirty: true,
        started: 1_700_000_000.0,
        finished: 1_700_000_012.5,
        steps_file: Some(&steps),
        checks_file: Some(&checks),
        verification_status: "passed",
    };
    let (text, count) = write_manifest(&tree, &options).unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        fs::read_to_string(tree.join("manifest.json")).unwrap(),
        text
    );
    let disk = json::parse(&text).unwrap();
    assert_eq!(disk.get("schema").unwrap().as_f64(), Some(1.0));
    assert_eq!(disk.get("version").unwrap().as_str(), Some("v0.0.0"));
    assert_eq!(disk.get("commit").unwrap().as_str(), Some(COMMIT));
    assert_eq!(disk.get("dirty"), Some(&json::Value::Bool(true)));
    assert_eq!(disk.get("duration_seconds").unwrap().as_f64(), Some(12.5));
    assert_eq!(
        disk.get("started_at").unwrap().as_str(),
        Some("2023-11-14T22:13:20Z")
    );
    assert_eq!(
        disk.get("built_at").unwrap().as_str(),
        Some("2023-11-14T22:13:32Z")
    );
    let verification = disk.get("verification").unwrap();
    assert_eq!(verification.get("status").unwrap().as_str(), Some("passed"));
    let checks = verification.get("checks").unwrap().as_array().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(
        checks[0].get("name").unwrap().as_str(),
        Some("hardware-memory")
    );
    assert_eq!(
        checks[0].get("duration_seconds").unwrap().as_f64(),
        Some(4.0)
    );
    let steps = disk.get("steps").unwrap().as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[1].get("status").unwrap().as_str(), Some("skipped"));
    assert_eq!(
        steps[1].get("note").unwrap().as_str(),
        Some("local reference files unavailable")
    );
    let artifacts = disk.get("artifacts").unwrap().as_array().unwrap();
    assert_eq!(artifacts.len(), 2);
    assert_eq!(
        artifacts[0].get("path").unwrap().as_str(),
        Some("firmware/player.bin")
    );
    assert_eq!(
        artifacts[0].get("bytes").unwrap().as_f64(),
        Some(rx.len() as f64)
    );
    assert_eq!(
        artifacts[0].get("sha256").unwrap().as_str(),
        Some(digest(&rx).as_str())
    );
    assert_eq!(
        artifacts[1].get("path").unwrap().as_str(),
        Some("web/pkg/app.wasm")
    );
    assert_eq!(
        artifacts[1].get("sha256").unwrap().as_str(),
        Some(digest(b"wasm fixture").as_str())
    );
    assert_eq!(iso_time(1_700_000_000.0), "2023-11-14T22:13:20Z");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn live_usb_identity_matching() {
    for (manufacturer, product) in LIVE_IDENTITIES {
        let mut image = Vec::new();
        for value in [*manufacturer, *product] {
            let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
            image.push((encoded.len() + 2) as u8);
            image.push(3);
            image.extend_from_slice(&encoded);
        }
        assert!(has_live_descriptors(&image));
    }
    let mut mixed = Vec::new();
    for value in ["OpenDAC", "EchoLab Live"] {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        mixed.push((encoded.len() + 2) as u8);
        mixed.push(3);
        mixed.extend_from_slice(&encoded);
    }
    assert!(!has_live_descriptors(&mixed));
    assert!(!has_live_descriptors(b"no descriptors"));
}

#[test]
fn readme_template_retains_binary_placeholder() {
    assert!(README.contains("{binary}"));
    assert!(!README.replace("{binary}", "x").contains("{binary}"));
}
