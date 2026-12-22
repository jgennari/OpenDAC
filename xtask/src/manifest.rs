//! Write the manifest for the local target/dist bundle.

use crate::json::{format_float, quote};
use crate::memory::minimum_low_rx_free_bytes;
use crate::metrics::{self, PlayerMetrics};
use crate::sha256::Sha256;
use opendac::nano_layout::Target;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const SCHEMA: u64 = 1;

pub fn host_identity() -> (String, String) {
    let os_name = match std::env::consts::OS {
        "macos" => "macos".to_string(),
        "linux" => "linux".to_string(),
        "windows" => "windows".to_string(),
        other => other.to_lowercase(),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64".to_string(),
        "x86_64" => "x86_64".to_string(),
        other => other.to_lowercase(),
    };
    (os_name, arch)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub name: String,
    pub status: String,
    pub duration_seconds: f64,
    pub note: Option<String>,
}

fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

pub fn read_records(path: Option<&Path>) -> Result<Vec<Record>, String> {
    let Some(path) = path else {
        return Ok(Vec::new());
    };
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut records = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            return Err(format!("invalid record: {line:?}"));
        }
        let seconds: f64 = parts[2]
            .parse()
            .map_err(|_| format!("invalid record: {line:?}"))?;
        records.push(Record {
            name: parts[0].to_string(),
            status: parts[1].to_string(),
            duration_seconds: round3(seconds),
            note: parts
                .get(3)
                .filter(|note| !note.is_empty())
                .map(|note| (*note).to_string()),
        });
    }
    Ok(records)
}

pub fn file_digest(path: &Path) -> Result<(u64, String), String> {
    let mut file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    let mut size = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((size, hasher.finalize_hex()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Artifact {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

fn walk_files(
    directory: &Path,
    prefix: &str,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let entries =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let name = match entry.file_name().into_string() {
            Ok(name) => name,
            Err(_) => entry.file_name().to_string_lossy().into_owned(),
        };
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        if metadata.is_dir() {
            walk_files(&path, &relative, out)?;
        } else if metadata.is_file() {
            out.push((relative, path));
        }
    }
    Ok(())
}

pub fn artifact_records(directory: &Path) -> Result<Vec<Artifact>, String> {
    let mut files = Vec::new();
    walk_files(directory, "", &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let mut artifacts = Vec::new();
    for (relative, path) in files {
        if relative == "manifest.json" {
            continue;
        }
        let (bytes, sha256) = file_digest(&path)?;
        artifacts.push(Artifact {
            path: relative,
            bytes,
            sha256,
        });
    }
    Ok(artifacts)
}

pub fn iso_time(epoch: f64) -> String {
    let seconds = epoch.floor() as i64;
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3600;
    let minute = (second_of_day % 3600) / 60;
    let second = second_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month, day)
}

enum Node {
    Str(String),
    Int(u64),
    Float(f64),
    Bool(bool),
    Array(Vec<Node>),
    Object(Vec<(String, Node)>),
}

fn write_node(node: &Node, indent: usize, out: &mut String) {
    match node {
        Node::Str(text) => out.push_str(&quote(text)),
        Node::Int(value) => out.push_str(&value.to_string()),
        Node::Float(value) => out.push_str(&format_float(*value)),
        Node::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Node::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                out.push_str(&" ".repeat(indent + 2));
                write_node(item, indent + 2, out);
                if index + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&" ".repeat(indent));
            out.push(']');
        }
        Node::Object(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push_str("{\n");
            for (index, (key, value)) in entries.iter().enumerate() {
                out.push_str(&" ".repeat(indent + 2));
                out.push_str(&quote(key));
                out.push_str(": ");
                write_node(value, indent + 2, out);
                if index + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&" ".repeat(indent));
            out.push('}');
        }
    }
}

fn record_node(record: &Record) -> Node {
    let mut fields = vec![
        ("name".to_string(), Node::Str(record.name.clone())),
        ("status".to_string(), Node::Str(record.status.clone())),
        (
            "duration_seconds".to_string(),
            Node::Float(record.duration_seconds),
        ),
    ];
    if let Some(note) = &record.note {
        fields.push(("note".to_string(), Node::Str(note.clone())));
    }
    Node::Object(fields)
}

pub struct ManifestOptions<'a> {
    pub version: &'a str,
    pub commit: &'a str,
    pub dirty: bool,
    pub started: f64,
    pub finished: f64,
    pub steps_file: Option<&'a Path>,
    pub checks_file: Option<&'a Path>,
    pub player_metrics_dir: Option<&'a Path>,
    pub verification_status: &'a str,
}

fn metrics_node(dir: Option<&Path>, artifacts: &[Artifact]) -> Result<Node, String> {
    let Some(dir) = dir else {
        return Ok(Node::Object(Vec::new()));
    };
    let mut profiles = Vec::new();
    for (target, artifact_path) in [
        (Target::Virtual, "firmware/player.bin"),
        (Target::Hardware, "firmware/opendac-hardware.elf"),
    ] {
        let profile = target.profile();
        let path = dir.join(format!("{profile}.tsv"));
        let text =
            fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let report = PlayerMetrics::parse(&text).map_err(|error| format!("{profile}: {error}"))?;
        report.validate(target)?;
        let expected = match target {
            Target::Virtual => &report.rx_sha256,
            Target::Hardware => &report.elf_sha256,
        };
        if !artifacts
            .iter()
            .any(|a| a.path == artifact_path && &a.sha256 == expected)
        {
            return Err(format!(
                "{profile} linked metrics do not match staged {artifact_path}"
            ));
        }
        profiles.push((
            profile.to_owned(),
            Node::Object(vec![
                ("elf_sha256".into(), Node::Str(report.elf_sha256)),
                ("rx_sha256".into(), Node::Str(report.rx_sha256)),
                (
                    "low_rx_free_bytes".into(),
                    Node::Int(report.low_rx_free_bytes),
                ),
                (
                    "low_rx_min_free_bytes".into(),
                    Node::Int(minimum_low_rx_free_bytes(profile)),
                ),
                ("workload".into(), Node::Str(metrics::WORKLOAD.into())),
                (
                    "msp_peak_bytes".into(),
                    Node::Int(report.msp_peak_bytes.into()),
                ),
                (
                    "msp_capacity_bytes".into(),
                    Node::Int(metrics::MSP_BYTES.into()),
                ),
                (
                    "psp_peak_bytes".into(),
                    Node::Int(report.psp_peak_bytes.into()),
                ),
                (
                    "psp_capacity_bytes".into(),
                    Node::Int(metrics::PSP_BYTES.into()),
                ),
                (
                    "stack_min_free_bytes".into(),
                    Node::Int(metrics::MIN_STACK_FREE_BYTES.into()),
                ),
            ]),
        ));
    }
    Ok(Node::Object(profiles))
}

pub fn build_manifest_json(
    directory: &Path,
    options: &ManifestOptions<'_>,
) -> Result<(String, usize), String> {
    let (os_name, arch) = host_identity();
    let checks = read_records(options.checks_file)?;
    let steps = read_records(options.steps_file)?;
    let artifacts = artifact_records(directory)?;
    let artifact_count = artifacts.len();
    let player_metrics = metrics_node(options.player_metrics_dir, &artifacts)?;
    let manifest = Node::Object(vec![
        ("schema".into(), Node::Int(SCHEMA)),
        ("version".into(), Node::Str(options.version.into())),
        ("commit".into(), Node::Str(options.commit.into())),
        ("dirty".into(), Node::Bool(options.dirty)),
        (
            "host".into(),
            Node::Object(vec![
                ("os".into(), Node::Str(os_name)),
                ("arch".into(), Node::Str(arch)),
            ]),
        ),
        ("started_at".into(), Node::Str(iso_time(options.started))),
        ("built_at".into(), Node::Str(iso_time(options.finished))),
        (
            "duration_seconds".into(),
            Node::Float(round3(options.finished - options.started)),
        ),
        (
            "verification".into(),
            Node::Object(vec![
                (
                    "status".into(),
                    Node::Str(options.verification_status.into()),
                ),
                (
                    "checks".into(),
                    Node::Array(checks.iter().map(record_node).collect()),
                ),
            ]),
        ),
        ("player_metrics".into(), player_metrics),
        (
            "steps".into(),
            Node::Array(steps.iter().map(record_node).collect()),
        ),
        (
            "artifacts".into(),
            Node::Array(
                artifacts
                    .iter()
                    .map(|artifact| {
                        Node::Object(vec![
                            ("path".into(), Node::Str(artifact.path.clone())),
                            ("bytes".into(), Node::Int(artifact.bytes)),
                            ("sha256".into(), Node::Str(artifact.sha256.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]);
    let mut text = String::new();
    write_node(&manifest, 0, &mut text);
    text.push('\n');
    Ok((text, artifact_count))
}

pub fn write_manifest(
    directory: &Path,
    options: &ManifestOptions<'_>,
) -> Result<(String, usize), String> {
    let (text, count) = build_manifest_json(directory, options)?;
    let output = directory.join("manifest.json");
    let temporary = directory.join(".manifest.json.tmp");
    fs::write(&temporary, text.as_bytes()).map_err(|error| error.to_string())?;
    #[cfg(windows)]
    if output.exists() {
        fs::remove_file(&output).map_err(|error| error.to_string())?;
    }
    fs::rename(&temporary, &output).map_err(|error| error.to_string())?;
    Ok((text, count))
}

pub fn cli(args: &[String]) -> i32 {
    let mut directory: Option<PathBuf> = None;
    let mut version = None;
    let mut commit = None;
    let mut dirty = false;
    let mut started = None;
    let mut finished = None;
    let mut steps_file: Option<PathBuf> = None;
    let mut checks_file: Option<PathBuf> = None;
    let mut player_metrics_dir: Option<PathBuf> = None;
    let mut verification_status = "not-run".to_string();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let take_value = |index: &mut usize| -> Option<String> {
            *index += 1;
            args.get(*index).cloned()
        };
        match arg.as_str() {
            "--dirty" => dirty = true,
            "--version" => version = take_value(&mut index),
            "--commit" => commit = take_value(&mut index),
            "--started" => started = take_value(&mut index),
            "--finished" => finished = take_value(&mut index),
            "--steps-file" => steps_file = take_value(&mut index).map(PathBuf::from),
            "--checks-file" => checks_file = take_value(&mut index).map(PathBuf::from),
            "--player-metrics-dir" => {
                let Some(path) = take_value(&mut index) else {
                    eprintln!("dist-manifest: --player-metrics-dir needs a directory");
                    return 2;
                };
                player_metrics_dir = Some(PathBuf::from(path));
            }
            "--verification-status" => {
                verification_status = take_value(&mut index).unwrap_or_default()
            }
            "-h" | "--help" => {
                println!(
                    "usage: dist-manifest <directory> --version V --commit SHA --started EPOCH --finished EPOCH [--player-metrics-dir DIR] [other options]"
                );
                return 0;
            }
            other if other.starts_with("--version=") => {
                version = other.strip_prefix("--version=").map(str::to_string)
            }
            other if other.starts_with("--commit=") => {
                commit = other.strip_prefix("--commit=").map(str::to_string)
            }
            other if other.starts_with("--started=") => {
                started = other.strip_prefix("--started=").map(str::to_string)
            }
            other if other.starts_with("--finished=") => {
                finished = other.strip_prefix("--finished=").map(str::to_string)
            }
            other if other.starts_with("--steps-file=") => {
                steps_file = other.strip_prefix("--steps-file=").map(PathBuf::from)
            }
            other if other.starts_with("--checks-file=") => {
                checks_file = other.strip_prefix("--checks-file=").map(PathBuf::from)
            }
            other if other.starts_with("--verification-status=") => {
                verification_status = other
                    .strip_prefix("--verification-status=")
                    .unwrap_or_default()
                    .to_string()
            }
            other if other.starts_with('-') => {
                eprintln!("dist-manifest: unknown option {other}");
                return 2;
            }
            other => {
                if directory.is_some() {
                    eprintln!("dist-manifest: unexpected argument {other}");
                    return 2;
                }
                directory = Some(PathBuf::from(other));
            }
        }
        index += 1;
    }
    let Some(directory) = directory else {
        eprintln!("dist-manifest: missing directory");
        return 2;
    };
    let Some(version) = version else {
        eprintln!("dist-manifest: --version is required");
        return 2;
    };
    let Some(commit) = commit else {
        eprintln!("dist-manifest: --commit is required");
        return 2;
    };
    let Some(started) = started.and_then(|value| value.parse::<f64>().ok()) else {
        eprintln!("dist-manifest: --started is required");
        return 2;
    };
    let Some(finished) = finished.and_then(|value| value.parse::<f64>().ok()) else {
        eprintln!("dist-manifest: --finished is required");
        return 2;
    };
    if !matches!(
        verification_status.as_str(),
        "not-run" | "passed" | "failed"
    ) {
        eprintln!("dist-manifest: invalid verification status {verification_status:?}");
        return 2;
    }
    let options = ManifestOptions {
        version: &version,
        commit: &commit,
        dirty,
        started,
        finished,
        steps_file: steps_file.as_deref(),
        checks_file: checks_file.as_deref(),
        player_metrics_dir: player_metrics_dir.as_deref(),
        verification_status: &verification_status,
    };
    match write_manifest(&directory, &options) {
        Ok((_, count)) => {
            println!(
                "Wrote {} ({count} artifacts, verification={verification_status})",
                directory.join("manifest.json").display()
            );
            0
        }
        Err(error) => {
            eprintln!("Manifest creation failed: {error}");
            1
        }
    }
}
