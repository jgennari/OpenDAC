//! Shared filesystem helpers and small formatting utilities.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Repository root baked in when the xtask crate is compiled.
pub fn root_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives directly under the repository root")
        .to_path_buf()
}

/// Make a path absolute without resolving `..` components, matching Path.absolute.
pub fn absolute_lexical(path: &Path, cwd: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// Resolve a path against an optional base, canonicalizing it when it exists.
pub fn resolve_path(path: &Path) -> PathBuf {
    if let Ok(resolved) = path.canonicalize() {
        return resolved;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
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

/// Open and read a bounded regular file, rejecting oversized or non-regular inputs.
pub fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|error| format!("{path:?}: {error}"))?;
    let info = file
        .metadata()
        .map_err(|error| format!("{path:?}: {error}"))?;
    if !info.is_file() || info.len() > limit as u64 {
        return Err("expected bounded regular file".into());
    }
    let mut data = Vec::new();
    file.by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| format!("{path:?}: {error}"))?;
    if data.len() > limit {
        return Err("expected bounded regular file".into());
    }
    Ok(data)
}

/// Create a unique temporary directory in `parent` and return its path.
pub fn unique_temp_dir(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    let pid = std::process::id();
    for _ in 0..10_000 {
        let serial = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!("{prefix}{pid}-{serial}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{candidate:?}: {error}")),
        }
    }
    Err("could not create temporary directory".into())
}

/// Format an unsigned integer with comma thousands separators.
pub fn commas(value: u64) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len() + text.len() / 3);
    for (index, ch) in text.chars().enumerate() {
        if index > 0 && (text.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Format a signed integer with comma thousands separators.
pub fn commas_i64(value: i64) -> String {
    if value < 0 {
        format!("-{}", commas(value.unsigned_abs()))
    } else {
        commas(value as u64)
    }
}

/// Extract the file name of a path as UTF-8.
pub fn file_name_string(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comma_grouping() {
        assert_eq!(commas(0), "0");
        assert_eq!(commas(999), "999");
        assert_eq!(commas(1000), "1,000");
        assert_eq!(commas(157412), "157,412");
        assert_eq!(commas_i64(-1234), "-1,234");
    }
}
