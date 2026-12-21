//! Produce the offline OpenDAC v0.2.0 audio baseline as JSON.

use crate::json::{self, Node};
use crate::sha256::{Sha256, digest as sha256_hex};
use crate::util::{file_name_string, resolve_path, root_dir};
use crate::zip::read_zip;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const F15: [(&str, &str); 2] = [
    (
        "menu.elf",
        "e6ae5abc089a36edefcb174de025e6c1d5d2184fb36060a42c685aafdce2f73e",
    ),
    (
        "menu.candidate",
        "428fcb2c22bbd8678eddc91d8f583495937aa8ce1abe904bd99b2f473e799c1b",
    ),
];
pub const F15_COMMIT: &str = "5db519ecbd9c0da78e7b4d1dcd6006fec963a462";
pub const RELEASE_NAME: &str = "OpenDAC-player-v0.1.1.zip";
pub const RELEASE_COMMIT: &str = "d1f5d25063b992d52776605be97d6c0e71a53dd6";
pub const RELEASE_SHA256: &str = "0161fe10168d9207b6036ad14c80fcf5575bf2f3aa0daeae02424525d335e8d2";
pub const FIXTURES: [(&str, &str, u64, u64); 3] = [
    ("here", "target/here/here.flac", 96000, 18350080),
    ("original_88200", "target/hires/88200.flac", 88200, 14985173),
    ("original_96000", "target/hires/96000.flac", 96000, 16416000),
];
pub const CAPTURES: [&str; 9] = [
    "d7anchor",
    "d8anchor",
    "d8analog",
    "d8whole",
    "d8cold",
    "f15whole",
    "f15gracie",
    "f15hoz48",
    "f15recipe",
];

const BUFFER_SIZE: usize = 1024 * 1024;

#[derive(Debug)]
pub enum Error {
    Missing(String),
    Message(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Missing(name) => write!(formatter, "missing {name}"),
            Error::Message(message) => formatter.write_str(message),
        }
    }
}

fn message<T>(text: impl Into<String>) -> Result<T, Error> {
    Err(Error::Message(text.into()))
}

fn missing_name(path: &Path) -> String {
    file_name_string(path).unwrap_or_else(|| path.display().to_string())
}

fn open_file(path: &Path) -> Result<File, Error> {
    File::open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Error::Missing(missing_name(path))
        } else {
            Error::Message(format!("{}: {error}", path.display()))
        }
    })
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Error::Missing(missing_name(path))
        } else {
            Error::Message(format!("{}: {error}", path.display()))
        }
    })
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn read_text(path: &Path) -> Result<String, Error> {
    let bytes = read_bytes(path)?;
    let text = String::from_utf8(bytes).map_err(|error| Error::Message(error.to_string()))?;
    Ok(normalize_newlines(&text))
}

fn read_ascii_text(path: &Path) -> Result<String, Error> {
    let bytes = read_bytes(path)?;
    if !bytes.is_ascii() {
        return message("'ascii' codec can't decode byte");
    }
    Ok(String::from_utf8(bytes).expect("ASCII is UTF-8"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digest {
    pub bytes: u64,
    pub sha256: String,
}

impl Digest {
    fn node(&self) -> Node {
        Node::object([
            ("bytes", Node::UInt(self.bytes)),
            ("sha256", Node::Str(self.sha256.clone())),
        ])
    }
}

pub fn digest_stream(reader: &mut impl Read) -> Result<Digest, Error> {
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = vec![0u8; BUFFER_SIZE];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| Error::Message(error.to_string()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok(Digest {
        bytes: size,
        sha256: hasher.finalize_hex(),
    })
}

pub fn file_digest(path: &Path) -> Result<Digest, Error> {
    let mut file = open_file(path)?;
    digest_stream(&mut file)
}

fn command_output(args: &[&str]) -> Result<Vec<u8>, Error> {
    let output = Command::new(args[0])
        .args(&args[1..])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Missing(args[0].to_string())
            } else {
                Error::Message(format!("{}: {error}", args[0]))
            }
        })?;
    if !output.status.success() {
        return message(format!(
            "{} failed (exit {})",
            args[0],
            output.status.code().unwrap_or(-1)
        ));
    }
    Ok(output.stdout)
}

#[derive(Debug, Clone, PartialEq)]
pub struct PcmReference {
    pub rate_hz: u64,
    pub channels: u64,
    pub source_bits: u64,
    pub frames: u64,
    pub flac: Digest,
    pub pcm_s32le: Digest,
}

impl PcmReference {
    fn node(&self) -> Node {
        Node::object([
            ("rate_hz", Node::UInt(self.rate_hz)),
            ("channels", Node::UInt(self.channels)),
            ("source_bits", Node::UInt(self.source_bits)),
            ("frames", Node::UInt(self.frames)),
            ("flac", self.flac.node()),
            ("pcm_s32le", self.pcm_s32le.node()),
        ])
    }
}

pub fn pcm_reference(path: &Path, rate: u64, expected_frames: u64) -> Result<PcmReference, Error> {
    let path_text = path.to_string_lossy().into_owned();
    let output = command_output(&[
        "ffprobe",
        "-v",
        "error",
        "-select_streams",
        "a",
        "-show_entries",
        "stream=codec_name,sample_rate,channels,bits_per_raw_sample",
        "-of",
        "json",
        &path_text,
    ])?;
    let text = String::from_utf8(output).map_err(|error| Error::Message(error.to_string()))?;
    let parsed = json::parse(&text).map_err(Error::Message)?;
    let streams = parsed
        .get("streams")
        .and_then(json::Value::as_array)
        .ok_or_else(|| Error::Message("'streams'".into()))?;
    if streams.len() != 1 {
        return message("expected exactly one audio stream");
    }
    let stream = streams[0]
        .as_object()
        .ok_or_else(|| Error::Message("expected an audio stream object".into()))?;
    let codec_ok = stream.get("codec_name").and_then(json::Value::as_str) == Some("flac");
    let expected_rate = rate.to_string();
    let rate_ok =
        stream.get("sample_rate").and_then(json::Value::as_str) == Some(expected_rate.as_str());
    let channels_ok = stream.get("channels").and_then(json::Value::as_f64) == Some(2.0);
    let bits_ok = stream
        .get("bits_per_raw_sample")
        .and_then(json::Value::as_str)
        == Some("24");
    if !(codec_ok && rate_ok && channels_ok && bits_ok) {
        return message(format!("expected stereo PCM24 FLAC at {rate} Hz"));
    }

    let mut child = Command::new("ffmpeg")
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-xerror")
        .arg("-i")
        .arg(path)
        .arg("-map")
        .arg("0:a:0")
        .arg("-c:a")
        .arg("pcm_s32le")
        .arg("-f")
        .arg("s32le")
        .arg("pipe:1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Missing("ffmpeg".into())
            } else {
                Error::Message(format!("ffmpeg: {error}"))
            }
        })?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::Message("FFmpeg stdout was not captured".into()))?;
    let pcm = digest_stream(&mut stdout)?;
    let status = child
        .wait()
        .map_err(|error| Error::Message(format!("ffmpeg: {error}")))?;
    if !status.success() {
        return message("FFmpeg decode failed");
    }
    let frames = pcm.bytes / 8;
    let remainder = pcm.bytes % 8;
    if remainder != 0 || frames != expected_frames {
        return message(format!(
            "expected {expected_frames} whole stereo frames, got {} PCM bytes",
            pcm.bytes
        ));
    }
    Ok(PcmReference {
        rate_hz: rate,
        channels: 2,
        source_bits: 24,
        frames,
        flac: file_digest(path)?,
        pcm_s32le: pcm,
    })
}

#[derive(Debug)]
pub enum ReleaseStatus {
    Missing,
    Verified {
        archive: Digest,
        player_bin: Digest,
        commit: &'static str,
    },
}

impl ReleaseStatus {
    fn node(&self) -> Node {
        match self {
            ReleaseStatus::Missing => Node::object([("status", Node::Str("missing".into()))]),
            ReleaseStatus::Verified {
                archive,
                player_bin,
                commit,
            } => Node::object([
                ("status", Node::Str("verified".into())),
                ("archive", archive.node()),
                ("player_bin", player_bin.node()),
                ("commit", Node::Str((*commit).into())),
            ]),
        }
    }
}

pub fn release_archive(path: &Path) -> Result<ReleaseStatus, Error> {
    release_archive_with_sha(path, RELEASE_SHA256)
}

pub fn release_archive_with_sha(path: &Path, expected_sha: &str) -> Result<ReleaseStatus, Error> {
    let name = file_name_string(path)
        .ok_or_else(|| Error::Message(format!("{}: missing file name", path.display())))?;
    let sidecar = path.with_file_name(format!("{name}.sha256"));
    if !path.exists() && !sidecar.exists() {
        return Ok(ReleaseStatus::Missing);
    }
    let archive = file_digest(path)?;
    let sidecar_text = read_ascii_text(&sidecar)?;
    let fields: Vec<&str> = sidecar_text.split_whitespace().collect();
    if fields != [expected_sha, RELEASE_NAME] || archive.sha256 != expected_sha {
        return message("release archive does not match its published checksum sidecar");
    }
    let bytes = read_bytes(path)?;
    let entries = read_zip(&bytes).map_err(Error::Message)?;
    let manifest_entry = entries
        .iter()
        .find(|entry| entry.name == "latest.json")
        .ok_or_else(|| Error::Message("missing latest.json in release archive".into()))?;
    let player_entry = entries
        .iter()
        .find(|entry| entry.name == "player.bin")
        .ok_or_else(|| Error::Message("missing player.bin in release archive".into()))?;
    let manifest_text = String::from_utf8(manifest_entry.data.clone())
        .map_err(|error| Error::Message(error.to_string()))?;
    let manifest = json::parse(&manifest_text).map_err(Error::Message)?;
    let payload = Digest {
        bytes: player_entry.data.len() as u64,
        sha256: sha256_hex(&player_entry.data),
    };
    let version_ok = manifest.get("version").and_then(json::Value::as_str) == Some("v0.1.1");
    let commit_ok = manifest.get("commit").and_then(json::Value::as_str) == Some(RELEASE_COMMIT);
    let size_ok = manifest.get("size").and_then(json::Value::as_f64) == Some(payload.bytes as f64);
    let sha_ok =
        manifest.get("sha256").and_then(json::Value::as_str) == Some(payload.sha256.as_str());
    if !(version_ok && commit_ok && size_ok && sha_ok) {
        return message("release archive has an unexpected manifest or payload");
    }
    Ok(ReleaseStatus::Verified {
        archive,
        player_bin: payload,
        commit: RELEASE_COMMIT,
    })
}

pub fn report_words(log: &str, prefix: &str, count: usize) -> Result<Vec<u64>, Error> {
    let lead = format!("{prefix} (");
    let mut matches: Vec<&str> = Vec::new();
    for line in log.split('\n') {
        let Some(rest) = line.strip_prefix(&lead) else {
            continue;
        };
        let Some(inner) = rest.strip_suffix(')') else {
            continue;
        };
        let parts: Vec<&str> = inner.split(", ").collect();
        if parts.len() == count
            && parts
                .iter()
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        {
            matches.push(inner);
        }
    }
    if matches.len() != 1 {
        return message(format!(
            "expected exactly one {prefix} report with {count} words"
        ));
    }
    let mut words = Vec::with_capacity(count);
    for part in matches[0].split(", ") {
        let word: u64 = part.parse().map_err(|_| {
            Error::Message(format!("{prefix} report contains a word outside u32 range"))
        })?;
        if word >= (1u64 << 32) {
            return message(format!("{prefix} report contains a word outside u32 range"));
        }
        words.push(word);
    }
    Ok(words)
}

pub fn full_fifo_us(rate_hz: u64) -> f64 {
    32.0 * 1_000_000.0 / (2.0 * rate_hz as f64)
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceGap {
    pub rate_hz: u64,
    pub playing_render_gap_us: u64,
    pub full_fifo_us: f64,
    pub gap_over_full_fifo_us: f64,
}

impl ServiceGap {
    fn node(&self) -> Node {
        Node::object([
            ("rate_hz", Node::UInt(self.rate_hz)),
            (
                "playing_render_gap_us",
                Node::UInt(self.playing_render_gap_us),
            ),
            ("full_fifo_us", Node::Float(self.full_fifo_us)),
            (
                "gap_over_full_fifo_us",
                Node::Float(self.gap_over_full_fifo_us),
            ),
        ])
    }
}

pub fn service_gap(log: &str, rate_hz: u64) -> Result<ServiceGap, Error> {
    let meter = report_words(log, "NTM1", 14)?;
    let gap = meter[12];
    let budget = full_fifo_us(rate_hz);
    Ok(ServiceGap {
        rate_hz,
        playing_render_gap_us: gap,
        full_fifo_us: budget,
        gap_over_full_fifo_us: gap as f64 - budget,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct HandoffWindow {
    pub rate_hz: i64,
    pub injected_completion_to_service_us: i64,
    pub completion_to_rearm_us: Option<i64>,
    pub completion_fifo_words: i64,
    pub source_reserve_frames_at_completion: i64,
    pub serializer_underrun_frame_slots_before_service: i64,
}

impl HandoffWindow {
    fn node(&self) -> Node {
        Node::object([
            ("rate_hz", Node::Int(self.rate_hz)),
            (
                "injected_completion_to_service_us",
                Node::Int(self.injected_completion_to_service_us),
            ),
            (
                "completion_to_rearm_us",
                self.completion_to_rearm_us.map_or(Node::Null, Node::Int),
            ),
            (
                "completion_fifo_words",
                Node::Int(self.completion_fifo_words),
            ),
            (
                "source_reserve_frames_at_completion",
                Node::Int(self.source_reserve_frames_at_completion),
            ),
            (
                "serializer_underrun_frame_slots_before_service",
                Node::Int(self.serializer_underrun_frame_slots_before_service),
            ),
        ])
    }
}

pub fn handoff_window(
    rate_hz: i64,
    delay_us: i64,
    fifo_words: i64,
    source_reserve_frames: i64,
) -> Result<HandoffWindow, Error> {
    if rate_hz <= 0
        || delay_us < 0
        || !(0..=32).contains(&fifo_words)
        || fifo_words % 2 != 0
        || source_reserve_frames < 0
    {
        return message("invalid handoff window");
    }
    let slots = (delay_us * rate_hz + 999_999) / 1_000_000;
    let rearm_us = if source_reserve_frames >= 480 {
        Some(delay_us)
    } else {
        None
    };
    Ok(HandoffWindow {
        rate_hz,
        injected_completion_to_service_us: delay_us,
        completion_to_rearm_us: rearm_us,
        completion_fifo_words: fifo_words,
        source_reserve_frames_at_completion: source_reserve_frames,
        serializer_underrun_frame_slots_before_service: (slots - fifo_words / 2).max(0),
    })
}

fn parse_commas(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit() || b == b',') {
        return None;
    }
    let digits: String = text.chars().filter(|ch| *ch != ',').collect();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn rx_bytes(line: &str) -> Option<u64> {
    let prefix = "RX image: ";
    let rest = line.strip_prefix(prefix)?;
    let rest = rest.strip_suffix(" B)")?;
    let (_, captured) = rest.rsplit_once(" (")?;
    parse_commas(captured)
}

fn margin_bytes(line: &str) -> Option<u64> {
    let rest = line.strip_prefix("Low RX ends at 0x")?;
    let (hex, captured) = rest.split_once(" with ")?;
    if hex.is_empty() || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let captured = captured.strip_suffix(" B to the high page")?;
    parse_commas(captured)
}

pub fn baseline(root: &Path, release_dir: &Path) -> Result<Node, Error> {
    let launch = root.join("target/launch");
    let mut f15_nodes = Vec::new();
    for (name, expected) in F15 {
        let digest = file_digest(&launch.join("f15").join(name))?;
        if digest.sha256 != expected {
            return message("f15 ELF or candidate differs from the pinned original");
        }
        f15_nodes.push((name.to_string(), digest.node()));
    }
    let mut capture_nodes = Vec::new();
    for name in CAPTURES {
        let digest = file_digest(&launch.join(format!("{name}.log")))?;
        capture_nodes.push((name.to_string(), digest.node()));
    }
    let here_replay = file_digest(&root.join("target/here/replay.log"))?;
    capture_nodes.push(("here_replay".to_string(), here_replay.node()));

    let recipe = read_text(&launch.join("f15recipe.log"))?;
    let recipe_lines: Vec<&str> = recipe.split('\n').collect();
    let rx = recipe_lines.iter().find_map(|line| rx_bytes(line));
    let margin = recipe_lines.iter().find_map(|line| margin_bytes(line));
    let identity = format!("ELF SHA-256 {}", F15[0].1);
    if rx.is_none() || margin.is_none() || !recipe_lines.iter().any(|line| *line == identity) {
        return message("f15 recipe log lacks linked size or matching ELF identity");
    }

    let mut gap_nodes = Vec::new();
    for name in ["d7anchor", "d8anchor", "d8analog"] {
        let log = read_text(&launch.join(format!("{name}.log")))?;
        let rate_hz = report_words(&log, "Final", 14)?[1];
        let gap = service_gap(&log, rate_hz)?;
        gap_nodes.push((name.to_string(), gap.node()));
    }
    let cold_log = read_text(&launch.join("d8cold.log"))?;
    let cold = report_words(&cold_log, "Final", 14)?;
    if (cold[1], cold[2], cold[4]) != (88200, 0, 25) || !(cold[13] > 0 && cold[13] < (1u64 << 31)) {
        return message("unexpected d8 cold-start cadence record");
    }

    let release = release_archive(&release_dir.join(RELEASE_NAME))?;
    let ffmpeg_output = command_output(&["ffmpeg", "-version"])?;
    let ffprobe_output = command_output(&["ffprobe", "-version"])?;
    let ffmpeg_version = String::from_utf8(ffmpeg_output)
        .map_err(|error| Error::Message(error.to_string()))?
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    let ffprobe_version = String::from_utf8(ffprobe_output)
        .map_err(|error| Error::Message(error.to_string()))?
        .lines()
        .next()
        .unwrap_or("")
        .to_string();

    let mut fixture_nodes = Vec::new();
    for (name, relative, rate, frames) in FIXTURES {
        let reference = pcm_reference(&root.join(relative), rate, frames)?;
        fixture_nodes.push((name.to_string(), reference.node()));
    }

    let mut budget_nodes = Vec::new();
    for rate in [44100u64, 48000, 88200, 96000] {
        budget_nodes.push((rate.to_string(), Node::Float(full_fifo_us(rate))));
    }
    let mut handoff_nodes = Vec::new();
    for rate in [88200i64, 96000] {
        for delay in [0i64, 442, 444, 468, 500] {
            for words in [16i64, 32] {
                for reserve in [0i64, 480] {
                    handoff_nodes.push(handoff_window(rate, delay, words, reserve)?.node());
                }
            }
        }
    }

    let inferred_frames = 1_920_000_000.0 / cold[13] as f64;
    Ok(Node::object([
        ("schema_version", Node::UInt(1)),
        (
            "f15",
            Node::object([
                ("commit", Node::Str(F15_COMMIT.into())),
                ("feature", Node::Str("live-native-full".into())),
                ("files", Node::Object(f15_nodes)),
                ("linked_rx_bytes", Node::UInt(rx.unwrap_or(0))),
                ("low_rx_margin_bytes", Node::UInt(margin.unwrap_or(0))),
            ]),
        ),
        ("release_virtual_nano", release.node()),
        ("ffmpeg_version", Node::Str(ffmpeg_version)),
        ("ffprobe_version", Node::Str(ffprobe_version)),
        ("fixtures", Node::Object(fixture_nodes)),
        ("local_capture_digests", Node::Object(capture_nodes)),
        ("historical_render_gaps", Node::Object(gap_nodes)),
        (
            "historical_silent_dma_cadence",
            Node::object([
                ("selected_rate_hz", Node::UInt(cold[1])),
                ("silent_frames", Node::UInt(1920)),
                ("elapsed_us", Node::UInt(cold[13])),
                ("inferred_frames_per_second", Node::Float(inferred_frames)),
            ]),
        ),
        ("full_fifo_budget_us_by_rate", Node::Object(budget_nodes)),
        (
            "injected_direct_handoff_windows",
            Node::Array(handoff_nodes),
        ),
    ]))
}

pub fn cli(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("usage: audio-baseline [--root PATH] [--release-dir PATH]");
        return 0;
    }
    let mut root_arg: Option<PathBuf> = None;
    let mut release_arg: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg.as_str(), None),
        };
        let mut value = || -> Result<String, ()> {
            if let Some(value) = inline {
                return Ok(value.to_string());
            }
            index += 1;
            match args.get(index) {
                Some(value) => Ok(value.clone()),
                None => {
                    eprintln!("audio-baseline: argument {name}: expected one argument");
                    Err(())
                }
            }
        };
        match name {
            "--root" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                root_arg = Some(PathBuf::from(raw));
            }
            "--release-dir" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                release_arg = Some(PathBuf::from(raw));
            }
            _ => {
                eprintln!("audio-baseline: unrecognized argument {arg}");
                return 2;
            }
        }
        index += 1;
    }
    let root_arg = root_arg.unwrap_or_else(root_dir);
    let root = resolve_path(&root_arg);
    let release_dir =
        release_arg.unwrap_or_else(|| root_arg.join("target/epic020/baseline-release"));
    match baseline(&root, &release_dir) {
        Ok(node) => {
            let node = json::sorted(node);
            match json::pretty(&node, 0) {
                Ok(text) => {
                    println!("{text}");
                    0
                }
                Err(error) => {
                    eprintln!("audio baseline: {error}");
                    1
                }
            }
        }
        Err(Error::Missing(name)) => {
            eprintln!("audio baseline: required input or tool missing ({name})");
            1
        }
        Err(Error::Message(error)) => {
            eprintln!("audio baseline: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unique_temp_dir;
    use crate::zip::{ZipEntry, write_zip};
    use std::process::Stdio;

    fn assert_close(actual: f64, expected: f64, epsilon: f64) {
        assert!(
            (actual - expected).abs() <= epsilon,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn render_gap_exceeds_nominal_full_fifo() {
        let log = "NTM1 (1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 444, 900)\n";
        let result = service_gap(log, 96000).unwrap();
        assert_eq!(result.playing_render_gap_us, 444);
        assert_close(result.full_fifo_us, 166.666667, 0.000005);
        assert_close(result.gap_over_full_fifo_us, 277.333333, 0.000005);
        for bad_log in [
            format!("{log}{log}"),
            log.replace("444", "-1"),
            log.replace("444", &(1u64 << 32).to_string()),
        ] {
            assert!(service_gap(&bad_log, 96000).is_err());
        }
    }

    #[test]
    fn injected_rearm_gap_with_source_ready() {
        for (delay, fifo, missed) in [
            (0, 16, 0),
            (166, 32, 0),
            (167, 32, 1),
            (444, 16, 35),
            (444, 32, 27),
            (500, 32, 32),
        ] {
            let result = handoff_window(96000, delay, fifo, 480).unwrap();
            assert_eq!(result.completion_to_rearm_us, Some(delay));
            assert_eq!(
                result.serializer_underrun_frame_slots_before_service,
                missed
            );
        }
    }

    #[test]
    fn source_starvation_remains_distinct_from_service_delay() {
        let result = handoff_window(96000, 0, 32, 0).unwrap();
        assert_eq!(result.completion_to_rearm_us, None);
        assert_eq!(result.serializer_underrun_frame_slots_before_service, 0);
        assert!(handoff_window(96000, 444, 33, 480).is_err());
    }

    #[test]
    fn archive_sidecar_and_payload() {
        let root = unique_temp_dir(&std::env::temp_dir(), "audio-baseline-").unwrap();
        let archive = root.join(RELEASE_NAME);
        assert!(matches!(
            release_archive(&archive).unwrap(),
            ReleaseStatus::Missing
        ));
        let payload = b"test RX".to_vec();
        let manifest = format!(
            "{{\"version\":\"v0.1.1\",\"commit\":\"{RELEASE_COMMIT}\",\"size\":{},\"sha256\":\"{}\"}}",
            payload.len(),
            sha256_hex(&payload)
        );
        let bytes = write_zip(&[
            ZipEntry {
                name: "latest.json".into(),
                data: manifest.into_bytes(),
                mode: 0,
                file_size: 0,
            },
            ZipEntry {
                name: "player.bin".into(),
                data: payload.clone(),
                mode: 0,
                file_size: 0,
            },
        ]);
        fs::write(&archive, &bytes).unwrap();
        let archive_sha = file_digest(&archive).unwrap().sha256;
        let sidecar = root.join(format!("{RELEASE_NAME}.sha256"));
        match release_archive_with_sha(&archive, &archive_sha) {
            Err(Error::Missing(name)) => {
                assert_eq!(name, format!("{RELEASE_NAME}.sha256"));
            }
            other => panic!("expected missing sidecar, got {other:?}"),
        }
        fs::write(&sidecar, format!("{archive_sha}  {RELEASE_NAME}\n")).unwrap();
        match release_archive_with_sha(&archive, &archive_sha).unwrap() {
            ReleaseStatus::Verified { player_bin, .. } => {
                assert_eq!(player_bin.sha256, sha256_hex(&payload));
            }
            ReleaseStatus::Missing => panic!("expected verified release"),
        }
        fs::write(&sidecar, format!("{}  {RELEASE_NAME}\n", "0".repeat(64))).unwrap();
        let error = release_archive_with_sha(&archive, &archive_sha).unwrap_err();
        assert!(
            matches!(&error, Error::Message(message) if message.contains("published checksum")),
            "unexpected error {error:?}"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    fn tool_available(name: &str) -> bool {
        Command::new(name)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[test]
    fn counts_stereo_frames_and_preserves_24_bits() {
        if !tool_available("ffmpeg") || !tool_available("ffprobe") {
            return;
        }
        let root = unique_temp_dir(&std::env::temp_dir(), "audio-baseline-pcm-").unwrap();
        let fixture = root.join("test.flac");
        let samples: [i32; 6] = [256, -256, i32::MIN, 2_147_483_647 - 255, 0, 0x1234_5600];
        let mut pcm = Vec::with_capacity(6 * 4 * 32);
        for _ in 0..32 {
            for sample in samples {
                pcm.extend_from_slice(&sample.to_le_bytes());
            }
        }
        let mut child = Command::new("ffmpeg")
            .arg("-v")
            .arg("error")
            .arg("-f")
            .arg("s32le")
            .arg("-ar")
            .arg("96000")
            .arg("-ac")
            .arg("2")
            .arg("-i")
            .arg("pipe:0")
            .arg("-c:a")
            .arg("flac")
            .arg("-bits_per_raw_sample")
            .arg("24")
            .arg(&fixture)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(&pcm).unwrap();
        }
        assert!(child.wait().unwrap().success());
        let result = pcm_reference(&fixture, 96000, 96).unwrap();
        assert_eq!(result.frames, 96);
        assert_eq!(
            result.pcm_s32le,
            Digest {
                bytes: pcm.len() as u64,
                sha256: sha256_hex(&pcm),
            }
        );
        let error = pcm_reference(&fixture, 96000, 97).unwrap_err();
        assert!(
            matches!(&error, Error::Message(message) if message.contains("expected 97 whole stereo frames")),
            "unexpected error {error:?}"
        );
        let error = pcm_reference(&fixture, 88200, 96).unwrap_err();
        assert!(
            matches!(&error, Error::Message(message) if message.contains("88200 Hz")),
            "unexpected error {error:?}"
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
