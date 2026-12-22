//! Release packaging, staging, and manifest checks.

use opendac_xtask::json;
use opendac_xtask::manifest::{ManifestOptions, iso_time, write_manifest};
use opendac_xtask::nano::{PLAYER_PROFILE, player_rx_limit};
use opendac_xtask::package_hardware::{DEVICE_IDENTITIES, has_device_descriptors};
use opendac_xtask::package_player::{README, package_rx};
use opendac_xtask::package_simulator::package_with;
use opendac_xtask::sha256::digest;
use opendac_xtask::stage_release::{ASSETS, MARKER, stage};
use opendac_xtask::zip::{inflate, read_zip, write_zip};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const VERSION: &str = "v0.2.5";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PLAYER: &str = "opendac-player-v0.2.5";

fn temp_root(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("opendac-xtask-{name}-{}", std::process::id()));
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
fn player_verification_and_staging() {
    let root = temp_root("staging");
    let repo = opendac_xtask::util::root_dir();
    let dist = root.join("dist");
    let web = root.join("web");
    let public = root.join("site");
    let rx = vec![0xaa; player_rx_limit(PLAYER_PROFILE).unwrap()];
    package_rx(VERSION, &rx, COMMIT, &dist, &repo).unwrap();
    let archive = format!("{PLAYER}.zip");
    assert_checksum(&dist, &archive);
    let mut entries = read_zip(&fs::read(dist.join(&archive)).unwrap()).unwrap();
    for entry in &entries {
        assert_eq!(entry.mode, 0o100644, "{}", entry.name);
    }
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

    let verification = Command::new(env!("CARGO_BIN_EXE_opendac-xtask"))
        .args(["verify-player", VERSION, COMMIT, "--dist"])
        .arg(&dist)
        .output()
        .unwrap();
    assert!(
        verification.status.success(),
        "{}",
        String::from_utf8_lossy(&verification.stderr)
    );
    assert_eq!(fs::read_dir(&dist).unwrap().count(), 2);

    let output = root.join("extracted player.bin");
    assert!(
        verify_player(VERSION, COMMIT, &dist, &output)
            .status
            .success()
    );
    assert_eq!(fs::read(&output).unwrap(), rx);

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;

        let unpacked = root.join("unzipped");
        fs::create_dir(&unpacked).unwrap();
        let extraction = Command::new("/bin/sh")
            .args([
                "-c",
                r#"umask 022; exec /usr/bin/unzip -q "$1" -d "$2""#,
                "unzip",
            ])
            .arg(dist.join(&archive))
            .arg(&unpacked)
            .output()
            .unwrap();
        assert!(
            extraction.status.success(),
            "{}",
            String::from_utf8_lossy(&extraction.stderr)
        );
        for (name, expected) in &files {
            let path = unpacked.join(name);
            assert_eq!(
                fs::symlink_metadata(&path).unwrap().mode(),
                0o100644,
                "{name}"
            );
            assert_eq!(&fs::read(path).unwrap(), expected, "{name}");
        }
    }

    // Releases such as v0.3.3 used zero Unix modes with the same ZIP layout.
    for entry in &mut entries {
        entry.mode = 0;
    }
    write_player_fixture(&dist, &archive, &write_zip(&entries));
    let legacy_output = root.join("legacy player.bin");
    assert!(
        verify_player(VERSION, COMMIT, &dist, &legacy_output)
            .status
            .success()
    );
    assert_eq!(fs::read(legacy_output).unwrap(), rx);
    let legacy_site = root.join("legacy-site");
    stage(VERSION, COMMIT, &web, &dist, &legacy_site, &repo).unwrap();
    assert_eq!(
        fs::read(legacy_site.join("firmware/player.bin")).unwrap(),
        rx
    );
    assert_eq!(
        fs::read(legacy_site.join("firmware/latest.json")).unwrap(),
        files["latest.json"]
    );
    let _ = fs::remove_dir_all(&root);
}

fn verify_player(version: &str, commit: &str, dist: &Path, output: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_opendac-xtask"))
        .args(["verify-player", version, commit, "--dist"])
        .arg(dist)
        .arg("--output")
        .arg(output)
        .output()
        .unwrap()
}

fn write_player_fixture(dist: &Path, name: &str, bytes: &[u8]) {
    fs::write(dist.join(name), bytes).unwrap();
    fs::write(
        dist.join(format!("{name}.sha256")),
        format!("{}  {name}\n", digest(bytes)),
    )
    .unwrap();
}

#[test]
fn rejects_invalid_player_archives_before_extracting() {
    let root = temp_root("verify-player");
    let repo = opendac_xtask::util::root_dir();
    let dist = root.join("dist");
    let output = root.join("player.bin");
    let public = root.join("site");
    let rx = vec![0xaa; player_rx_limit(PLAYER_PROFILE).unwrap()];
    let archive = package_rx(VERSION, &rx, COMMIT, &dist, &repo).unwrap();
    let name = archive.file_name().unwrap().to_str().unwrap();
    let checksum_path = dist.join(format!("{name}.sha256"));
    let bytes = fs::read(&archive).unwrap();
    let entries = read_zip(&bytes).unwrap();
    let expect_error = |version: &str, commit: &str, message: &str| {
        let result = verify_player(version, commit, &dist, &output);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains(message), "{stderr}");
        assert!(!output.exists());
        let stage_error = stage(version, commit, &root, &dist, &public, &repo).unwrap_err();
        assert!(stage_error.contains(message), "{stage_error}");
        assert!(!public.exists());
    };

    expect_error("0.2.5", COMMIT, "version tag and full commit");
    expect_error(VERSION, "aaaa", "version tag and full commit");
    expect_error(VERSION, &"b".repeat(40), "release manifest");

    let name_other_version = "opendac-player-v0.2.6.zip";
    let mut wrong_version = entries.clone();
    wrong_version[0].name = "opendac-player-v0.2.6.bin".into();
    write_player_fixture(&dist, name_other_version, &write_zip(&wrong_version));
    expect_error("v0.2.6", COMMIT, "release manifest");

    for checksum in [
        format!("{}  {name}\n", "0".repeat(64)),
        format!("{}  wrong.zip\n", digest(&bytes)),
        format!("{}  {name} extra\n", digest(&bytes)),
    ] {
        fs::write(&checksum_path, checksum).unwrap();
        expect_error(VERSION, COMMIT, "checksum mismatch");
    }
    fs::remove_file(&checksum_path).unwrap();
    expect_error(VERSION, COMMIT, "Missing opendac-player-v0.2.5.zip.sha256");

    write_player_fixture(&dist, name, &bytes[..bytes.len() - 1]);
    expect_error(VERSION, COMMIT, "invalid ZIP archive");
    let mut wrong_local_name = bytes.clone();
    wrong_local_name[30] = b'X';
    write_player_fixture(&dist, name, &wrong_local_name);
    expect_error(VERSION, COMMIT, "Invalid player ZIP layout");

    for old_member in ["player.bin", "opendac-player.bin"] {
        let mut renamed = entries.clone();
        renamed[0].name = old_member.into();
        write_player_fixture(&dist, name, &write_zip(&renamed));
        expect_error(VERSION, COMMIT, "Unexpected player archive members");
    }
    let mut missing = entries.clone();
    missing.pop();
    write_player_fixture(&dist, name, &write_zip(&missing));
    expect_error(VERSION, COMMIT, "Unexpected player archive members");
    let mut duplicate = entries.clone();
    duplicate[2] = duplicate[1].clone();
    write_player_fixture(&dist, name, &write_zip(&duplicate));
    expect_error(VERSION, COMMIT, "Unexpected player archive members");

    let mut wrong_size = entries.clone();
    wrong_size[0].data.pop();
    write_player_fixture(&dist, name, &write_zip(&wrong_size));
    expect_error(VERSION, COMMIT, "Virtual Nano player size");
    let mut wrong_hash = entries.clone();
    wrong_hash[0].data[0] ^= 1;
    write_player_fixture(&dist, name, &write_zip(&wrong_hash));
    expect_error(VERSION, COMMIT, "release manifest");
    let mut wrong_manifest_size = entries;
    wrong_manifest_size[1].data = std::str::from_utf8(&wrong_manifest_size[1].data)
        .unwrap()
        .replace(&format!("\"size\": {}", rx.len()), "\"size\": 0")
        .into_bytes();
    write_player_fixture(&dist, name, &write_zip(&wrong_manifest_size));
    expect_error(VERSION, COMMIT, "release manifest");

    fs::remove_file(archive).unwrap();
    fs::remove_file(checksum_path).unwrap();
    write_player_fixture(&dist, "OpenDAC-player-v0.2.5.zip", &bytes);
    expect_error(VERSION, COMMIT, "Missing opendac-player-v0.2.5.zip");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn linux_and_windows_simulator_names() {
    let root = temp_root("simulator");
    let repo = opendac_xtask::util::root_dir();
    let dist = root.join("dist");
    let target = root.join("cargo");
    fs::create_dir_all(target.join("release")).unwrap();
    for (system, machine, suffix, extension, executable_mode) in [
        ("Linux", "x86_64", "", ".tar.gz", true),
        ("Windows", "AMD64", ".exe", ".zip", false),
    ] {
        let fixture = target.join(format!("release/opendac-sim{suffix}"));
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
                if program.ends_with("opendac-sim") || program.ends_with("opendac-sim.exe") {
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
        player_metrics_dir: None,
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
fn device_usb_identity_matching() {
    for (manufacturer, product) in DEVICE_IDENTITIES {
        let mut image = Vec::new();
        for value in [*manufacturer, *product] {
            let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
            image.push((encoded.len() + 2) as u8);
            image.push(3);
            image.extend_from_slice(&encoded);
        }
        assert!(has_device_descriptors(&image));
    }
    let mut mixed = Vec::new();
    for value in ["OpenDAC", "EchoLab Live"] {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        mixed.push((encoded.len() + 2) as u8);
        mixed.push(3);
        mixed.extend_from_slice(&encoded);
    }
    assert!(!has_device_descriptors(&mixed));
    assert!(!has_device_descriptors(b"no descriptors"));
}

#[test]
fn readme_template_retains_binary_placeholder() {
    assert!(README.contains("{binary}"));
    assert!(!README.replace("{binary}", "x").contains("{binary}"));
}

#[test]
fn dist_manifest_requires_matching_linked_player_metrics() {
    use opendac_xtask::metrics::{PlayerMetrics, WORKLOAD};
    use opendac_xtask::sha256::digest;

    let root = temp_root("manifest-linked-metrics");
    let dist = root.join("dist");
    let firmware = dist.join("firmware");
    let reports = root.join("reports");
    fs::create_dir_all(&firmware).unwrap();
    fs::create_dir_all(&reports).unwrap();
    fs::write(firmware.join("player.bin"), b"virtual RX").unwrap();
    fs::write(firmware.join("opendac-hardware.elf"), b"hardware ELF").unwrap();
    let options = ManifestOptions {
        version: "v0.0.0",
        commit: COMMIT,
        dirty: false,
        started: 1_700_000_000.0,
        finished: 1_700_000_002.0,
        steps_file: None,
        checks_file: None,
        player_metrics_dir: Some(&reports),
        verification_status: "not-run",
    };
    let virtual_report = PlayerMetrics {
        elf_sha256: digest(b"virtual ELF"),
        rx_sha256: digest(b"virtual RX"),
        low_rx_free_bytes: 60,
        msp_peak_bytes: 112,
        psp_peak_bytes: 3712,
    };
    let hardware_report = PlayerMetrics {
        elf_sha256: digest(b"hardware ELF"),
        rx_sha256: digest(b"hardware RX"),
        low_rx_free_bytes: 36_024,
        ..virtual_report
    };
    fs::write(reports.join("virtual.tsv"), virtual_report.record()).unwrap();
    assert!(
        write_manifest(&dist, &options)
            .unwrap_err()
            .contains("hardware.tsv")
    );
    fs::write(reports.join("hardware.tsv"), hardware_report.record()).unwrap();
    let (text, count) = write_manifest(&dist, &options).unwrap();
    assert_eq!(count, 2);
    let manifest = json::parse(&text).unwrap();
    let metrics = manifest.get("player_metrics").unwrap();
    let virtual_node = metrics.get("virtual").unwrap();
    assert_eq!(
        virtual_node.get("workload").unwrap().as_str(),
        Some(WORKLOAD)
    );
    assert_eq!(
        virtual_node.get("psp_peak_bytes").unwrap().as_f64(),
        Some(3712.0)
    );
    let hardware_node = metrics.get("hardware").unwrap();
    assert_eq!(
        hardware_node.get("low_rx_free_bytes").unwrap().as_f64(),
        Some(36_024.0)
    );
    fs::write(
        firmware.join("opendac-hardware.elf"),
        b"different hardware ELF",
    )
    .unwrap();
    assert!(
        write_manifest(&dist, &options)
            .unwrap_err()
            .contains("do not match staged")
    );
    assert_eq!(
        fs::read_to_string(dist.join("manifest.json")).unwrap(),
        text
    );
    fs::remove_dir_all(root).unwrap();
}
