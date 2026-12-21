//! Stage 48 kHz FLAC copies of high-rate stereo recordings in a separate directory.

use crate::util::unique_temp_dir;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlacInfo {
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
    pub frames: u64,
    pub max_block: u32,
}

#[derive(Debug)]
pub enum PrepareError {
    Exists(PathBuf),
    Message(String),
}

impl fmt::Display for PrepareError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrepareError::Exists(path) => write!(formatter, "{}", path.display()),
            PrepareError::Message(message) => formatter.write_str(message),
        }
    }
}

#[derive(Debug)]
pub enum RunError {
    Usage(String),
    Prepare(PrepareError),
}

pub fn parse_info(prefix: &[u8], label: &str) -> Result<FlacInfo, String> {
    if prefix.len() != 42
        || &prefix[..4] != b"fLaC"
        || prefix[4] & 127 != 0
        || &prefix[5..8] != b"\0\0\x22"
    {
        return Err(format!("Missing native FLAC STREAMINFO in {label}"));
    }
    let config = u64::from_be_bytes(prefix[18..26].try_into().expect("slice length"));
    Ok(FlacInfo {
        rate: (config >> 44) as u32,
        channels: (((config >> 41) & 7) + 1) as u32,
        bits: (((config >> 36) & 31) + 1) as u32,
        frames: config & ((1u64 << 36) - 1),
        max_block: u16::from_be_bytes([prefix[10], prefix[11]]) as u32,
    })
}

pub fn info(path: &Path) -> Result<FlacInfo, PrepareError> {
    let file = File::open(path)
        .map_err(|error| PrepareError::Message(format!("{}: {error}", path.display())))?;
    let mut prefix = Vec::with_capacity(42);
    file.take(42)
        .read_to_end(&mut prefix)
        .map_err(|error| PrepareError::Message(format!("{}: {error}", path.display())))?;
    parse_info(&prefix, &path.display().to_string()).map_err(PrepareError::Message)
}

pub fn should_stage(original: &FlacInfo) -> bool {
    matches!(original.rate, 88200 | 96000) && original.channels == 2
}

pub fn validate_converted(
    source: &Path,
    original: &FlacInfo,
    converted: &FlacInfo,
) -> Result<(), String> {
    let format_matches = (converted.rate, converted.channels, converted.bits) == (48_000, 2, 16);
    let block_ok = converted.max_block <= 4608;
    let samples_ok = converted.frames != 0;
    let duration_ok = original.frames == 0
        || (converted.frames as f64 - original.frames as f64 * 48_000.0 / original.rate as f64)
            .abs()
            <= 1.0;
    if format_matches && block_ok && samples_ok && duration_ok {
        Ok(())
    } else {
        Err(format!(
            "Unexpected converted format or duration for {}",
            source.display()
        ))
    }
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn prepare(source: &Path, destination: &Path) -> Result<bool, PrepareError> {
    let original = info(source)?;
    if !should_stage(&original) {
        return Ok(false);
    }
    if destination.exists() {
        return Err(PrepareError::Exists(destination.to_path_buf()));
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| PrepareError::Message(format!("{}: {error}", parent.display())))?;
    let temp = unique_temp_dir(parent, "prepare-nano-flac-").map_err(PrepareError::Message)?;
    let _cleanup = Cleanup(temp.clone());
    let out = temp.join("track.flac");
    let status = Command::new("ffmpeg")
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-xerror")
        .arg("-i")
        .arg(source)
        .arg("-map")
        .arg("0:a:0")
        .arg("-map_metadata")
        .arg("0")
        .arg("-af")
        .arg("aresample=48000:osf=s16:dither_method=triangular")
        .arg("-c:a")
        .arg("flac")
        .arg("-compression_level")
        .arg("5")
        .arg("-frame_size")
        .arg("4096")
        .arg(&out)
        .status()
        .map_err(|error| PrepareError::Message(format!("ffmpeg: {error}")))?;
    if !status.success() {
        return Err(PrepareError::Message(format!(
            "ffmpeg failed (exit {})",
            status.code().unwrap_or(-1)
        )));
    }
    let converted = info(&out)?;
    validate_converted(source, &original, &converted).map_err(PrepareError::Message)?;
    let mut input = File::open(&out)
        .map_err(|error| PrepareError::Message(format!("{}: {error}", out.display())))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                PrepareError::Exists(destination.to_path_buf())
            } else {
                PrepareError::Message(format!("{}: {error}", destination.display()))
            }
        })?;
    io::copy(&mut input, &mut output)
        .map_err(|error| PrepareError::Message(format!("{}: {error}", destination.display())))?;
    Ok(true)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_non_strict(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let normalized = normalize_lexical(&absolute);
    let mut existing = normalized.clone();
    let mut tail = Vec::new();
    loop {
        if let Ok(canonical) = existing.canonicalize() {
            let mut resolved = canonical;
            for part in tail.iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
        match existing.file_name() {
            Some(name) => {
                tail.push(name.to_os_string());
                if !existing.pop() {
                    break;
                }
            }
            None => break,
        }
    }
    normalized
}

fn collect_entries(directory: &Path, entries: &mut Vec<PathBuf>) -> Result<(), String> {
    let children =
        fs::read_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    for child in children {
        let child = child.map_err(|error| error.to_string())?;
        let path = child.path();
        entries.push(path.clone());
        let metadata =
            fs::symlink_metadata(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            collect_entries(&path, entries)?;
        }
    }
    Ok(())
}

pub fn run(source: &Path, destination: &Path) -> Result<Vec<PathBuf>, RunError> {
    let root = fs::canonicalize(source).map_err(|error| {
        RunError::Prepare(PrepareError::Message(format!(
            "{}: {error}",
            source.display()
        )))
    })?;
    let target = resolve_non_strict(destination);
    if !root.is_dir() || target.starts_with(&root) || root.starts_with(&target) {
        return Err(RunError::Usage(
            "Use separate, non-overlapping source and output directories".into(),
        ));
    }
    let mut entries = Vec::new();
    collect_entries(&root, &mut entries)
        .map_err(|message| RunError::Prepare(PrepareError::Message(message)))?;
    entries.sort();
    let mut staged = Vec::new();
    for path in entries {
        let Ok(relative) = path.strip_prefix(&root) else {
            continue;
        };
        let extension_ok = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("flac"));
        if !extension_ok {
            continue;
        }
        let hidden = relative.components().any(|component| {
            component
                .as_os_str()
                .to_str()
                .is_some_and(|part| part.starts_with('.'))
        });
        if hidden {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        let dest = target.join(relative);
        let resolved_dest = resolve_non_strict(&dest);
        if !resolved_dest.starts_with(&target) {
            return Err(RunError::Usage(format!(
                "Output escapes destination directory: {}",
                dest.display()
            )));
        }
        match prepare(&path, &dest) {
            Ok(true) => staged.push(dest),
            Ok(false) => {}
            Err(error) => return Err(RunError::Prepare(error)),
        }
    }
    Ok(staged)
}

pub fn cli(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("usage: prepare-nano-flac <source> <destination>");
        return 0;
    }
    if args.len() != 2 {
        eprintln!("prepare-nano-flac: error: expected <source> and <destination> directories");
        return 2;
    }
    let source = PathBuf::from(&args[0]);
    let destination = PathBuf::from(&args[1]);
    match run(&source, &destination) {
        Ok(staged) => {
            for path in staged {
                println!("{}", path.display());
            }
            0
        }
        Err(RunError::Usage(message)) => {
            eprintln!("prepare-nano-flac: error: {message}");
            2
        }
        Err(RunError::Prepare(error)) => {
            eprintln!("prepare-nano-flac: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::process::Stdio;

    fn flac_header(rate: u32, channels: u32, bits: u32, frames: u64, max_block: u16) -> Vec<u8> {
        let config = ((rate as u64) << 44)
            | (((channels - 1) as u64) << 41)
            | (((bits - 1) as u64) << 36)
            | (frames & ((1u64 << 36) - 1));
        let mut prefix = vec![0u8; 42];
        prefix[..4].copy_from_slice(b"fLaC");
        prefix[4] = 0;
        prefix[5..8].copy_from_slice(b"\0\0\x22");
        prefix[10..12].copy_from_slice(&max_block.to_be_bytes());
        prefix[18..26].copy_from_slice(&config.to_be_bytes());
        prefix
    }

    #[test]
    fn parses_streaminfo_and_rejects_missing_header() {
        let prefix = flac_header(88_200, 2, 24, 123_456, 4096);
        assert_eq!(
            parse_info(&prefix, "x.flac").unwrap(),
            FlacInfo {
                rate: 88_200,
                channels: 2,
                bits: 24,
                frames: 123_456,
                max_block: 4096,
            }
        );
        let mut bad_magic = prefix.clone();
        bad_magic[0] = b'X';
        assert!(
            parse_info(&bad_magic, "x.flac")
                .unwrap_err()
                .contains("Missing native FLAC STREAMINFO in x.flac")
        );
        assert!(
            parse_info(&prefix[..41], "x.flac")
                .unwrap_err()
                .contains("Missing native FLAC STREAMINFO")
        );
        let mut bad_type = prefix.clone();
        bad_type[4] = 1;
        assert!(parse_info(&bad_type, "x.flac").is_err());
        let mut bad_len = prefix;
        bad_len[5] = 1;
        assert!(parse_info(&bad_len, "x.flac").is_err());
    }

    #[test]
    fn stages_only_high_rate_stereo_and_validates_output() {
        let high = FlacInfo {
            rate: 96_000,
            channels: 2,
            bits: 24,
            frames: 96_000,
            max_block: 4096,
        };
        assert!(should_stage(&high));
        assert!(should_stage(&FlacInfo {
            rate: 88_200,
            ..high
        }));
        assert!(!should_stage(&FlacInfo {
            rate: 44_100,
            ..high
        }));
        assert!(!should_stage(&FlacInfo {
            channels: 1,
            ..high
        }));
        let converted = FlacInfo {
            rate: 48_000,
            channels: 2,
            bits: 16,
            frames: 48_000,
            max_block: 4096,
        };
        validate_converted(Path::new("in.flac"), &high, &converted).unwrap();
        let mut bad = converted;
        bad.max_block = 4609;
        assert!(validate_converted(Path::new("in.flac"), &high, &bad).is_err());
        let mut bad = converted;
        bad.frames = 0;
        assert!(validate_converted(Path::new("in.flac"), &high, &bad).is_err());
        let mut bad = converted;
        bad.frames = 48_002;
        assert!(validate_converted(Path::new("in.flac"), &high, &bad).is_err());
        let mut bad = converted;
        bad.bits = 24;
        assert!(validate_converted(Path::new("in.flac"), &high, &bad).is_err());
        let original = FlacInfo { frames: 0, ..high };
        assert!(validate_converted(Path::new("in.flac"), &original, &converted).is_ok());
        let converted_without_duration = FlacInfo {
            frames: 0,
            ..converted
        };
        assert!(
            validate_converted(Path::new("in.flac"), &original, &converted_without_duration)
                .is_err()
        );
    }

    fn ffmpeg_available() -> bool {
        Command::new("ffmpeg")
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    fn collect_flac(path: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let child = entry.path();
            if child.is_dir() {
                collect_flac(&child, found);
            } else if child
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("flac"))
            {
                found.push(child);
            }
        }
    }

    #[test]
    fn stage_only_high_rate_and_protect_originals() {
        if !ffmpeg_available() {
            return;
        }
        let root = unique_temp_dir(&std::env::temp_dir(), "prepare-flac-").unwrap();
        let source = root.join("original");
        let output = root.join("portable");
        let album = source.join("Artist/Album");
        fs::create_dir_all(&album).unwrap();
        for rate in [44_100u32, 88_200, 96_000] {
            let path = album.join(format!("{rate}.FLAC"));
            let status = Command::new("ffmpeg")
                .arg("-v")
                .arg("error")
                .arg("-f")
                .arg("lavfi")
                .arg("-i")
                .arg(format!(
                    "sine=frequency=440:sample_rate={rate}:duration=0.1"
                ))
                .arg("-ac")
                .arg("2")
                .arg("-sample_fmt")
                .arg("s32")
                .arg("-metadata")
                .arg("title=Demo")
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let mut originals = BTreeMap::new();
        for entry in fs::read_dir(&album).unwrap() {
            let path = entry.unwrap().path();
            originals.insert(path.clone(), fs::read(&path).unwrap());
        }
        fs::write(album.join("._junk.FLAC"), b"appledouble").unwrap();
        let staged = run(&source, &output).unwrap();
        assert_eq!(staged.len(), 2);
        match run(&source, &output) {
            Err(RunError::Prepare(PrepareError::Exists(_))) => {}
            other => panic!("expected existing destination error, got {other:?}"),
        }
        let mut found = Vec::new();
        collect_flac(&output, &mut found);
        assert_eq!(found.len(), 2);
        for (path, contents) in &originals {
            assert_eq!(&fs::read(path).unwrap(), contents);
            let copy = output.join(path.strip_prefix(&source).unwrap());
            if path.file_stem().unwrap() == "44100" {
                assert!(!copy.exists());
            } else {
                assert_eq!(
                    info(&copy).unwrap(),
                    FlacInfo {
                        rate: 48_000,
                        channels: 2,
                        bits: 16,
                        frames: 4800,
                        max_block: 4096,
                    }
                );
                let data: Vec<u8> = fs::read(&copy)
                    .unwrap()
                    .into_iter()
                    .map(|byte| byte.to_ascii_lowercase())
                    .collect();
                assert!(
                    data.windows(b"title=demo".len())
                        .any(|window| window == b"title=demo")
                );
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
