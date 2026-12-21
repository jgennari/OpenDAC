//! Summarize host LCOV line hits for the three source trees, excluding tests.

use crate::util::resolve_path;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const GROUPS: &[&str] = &["src", "board/src", "sim/src"];

fn test_lines(source: &str) -> Result<BTreeSet<usize>, String> {
    // Match the repository's rustfmt layout, including nested test modules.
    let lines: Vec<&str> = source.lines().collect();
    let mut skip = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(indent) = line.strip_suffix("mod tests {") else {
            continue;
        };
        if !indent.chars().all(|character| character == ' ') {
            continue;
        }
        let closing = format!("{indent}}}");
        let end = lines
            .iter()
            .enumerate()
            .skip(index + 1)
            .find(|(_, candidate)| **candidate == closing)
            .map(|(line_index, _)| line_index)
            .ok_or_else(|| {
                format!(
                    "could not find closing brace for mod tests at line {}",
                    index + 1
                )
            })?;
        for line_number in (index + 1)..=(end + 1) {
            skip.insert(line_number);
        }
    }
    Ok(skip)
}

fn resolve_relative(raw: &str, cwd: &Path) -> Result<(PathBuf, PathBuf), String> {
    let candidate = Path::new(raw);
    let absolute = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    };
    let resolved = resolve_path(&absolute);
    let cwd_resolved = resolve_path(cwd);
    let relative = resolved
        .strip_prefix(&cwd_resolved)
        .map_err(|_| format!("{raw}: outside working directory"))?
        .to_path_buf();
    Ok((relative, resolved))
}

pub fn summarize(report: &Path) -> Result<String, String> {
    let text =
        fs::read_to_string(report).map_err(|error| format!("{}: {error}", report.display()))?;
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    summarize_text(&text, &cwd)
}

pub fn summarize_text(report: &str, cwd: &Path) -> Result<String, String> {
    let mut totals: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut hits: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut files: Vec<(PathBuf, usize)> = Vec::new();
    let mut file_indexes: BTreeMap<PathBuf, usize> = BTreeMap::new();
    let mut group: Option<&'static str> = None;
    let mut skip = BTreeSet::new();
    let mut current_file: Option<usize> = None;
    for record in report.lines() {
        if let Some(raw) = record.strip_prefix("SF:") {
            let (path, absolute) = resolve_relative(raw, cwd)?;
            group = GROUPS.iter().copied().find(|root| path.starts_with(root));
            if group.is_none()
                || path.starts_with("board/src/bin")
                || path.file_name().and_then(|name| name.to_str()) == Some("tests.rs")
            {
                group = None;
                continue;
            }
            let source = fs::read_to_string(&absolute)
                .map_err(|error| format!("{}: {error}", absolute.display()))?;
            skip = test_lines(&source)?;
            let index = match file_indexes.get(&path) {
                Some(&index) => {
                    files[index].1 = 0;
                    index
                }
                None => {
                    let index = files.len();
                    file_indexes.insert(path.clone(), index);
                    files.push((path, 0));
                    index
                }
            };
            current_file = Some(index);
        } else if let (Some(active), Some(rest)) = (group, record.strip_prefix("DA:")) {
            let mut fields = rest.split(',');
            let line_number: usize = fields
                .next()
                .ok_or_else(|| "malformed DA record".to_string())?
                .parse()
                .map_err(|_| "malformed DA line".to_string())?;
            let count: i64 = fields
                .next()
                .ok_or_else(|| "malformed DA record".to_string())?
                .parse()
                .map_err(|_| "malformed DA count".to_string())?;
            if !skip.contains(&line_number) {
                *totals.entry(active).or_default() += 1;
                if count > 0 {
                    *hits.entry(active).or_default() += 1;
                } else {
                    hits.entry(active).or_default();
                }
                if count == 0 {
                    let index = current_file.ok_or_else(|| "DA record before SF".to_string())?;
                    files[index].1 += 1;
                }
            }
        }
    }

    let mut output = String::from("Host Rust lines (excluding tests and board binaries)\n");
    for group in GROUPS {
        let total = *totals.get(group).unwrap_or(&0);
        if total == 0 {
            return Err(format!("Missing coverage for {group}"));
        }
        let hit = *hits.get(group).unwrap_or(&0);
        let percentage = hit as f64 / total as f64 * 100.0;
        output.push_str(&format!(
            "{group:<12} {hit:>5}/{total:<5} {percentage:>5.1}%\n"
        ));
    }
    output.push_str("Most uncovered lines\n");
    let mut ordered = files;
    ordered.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    for (path, uncovered) in ordered.iter().take(6) {
        output.push_str(&format!("{uncovered:>5}  {}\n", path.display()));
    }
    Ok(output)
}

pub fn cli(args: &[String]) -> i32 {
    match args {
        [arg] if arg == "-h" || arg == "--help" => {
            println!("usage: coverage-summary <lcov>");
            0
        }
        [report] => {
            let result = summarize(Path::new(report));
            match result {
                Ok(text) => {
                    print!("{text}");
                    0
                }
                Err(error) => {
                    eprintln!("coverage-summary: {error}");
                    1
                }
            }
        }
        [] => {
            eprintln!("coverage-summary: missing lcov file");
            2
        }
        _ => {
            eprintln!("coverage-summary: unexpected argument");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unique_temp_dir;

    #[test]
    fn skips_rustfmt_test_modules() {
        let source = "fn a() {}\nmod tests {\n    fn t() {\n    }\n}\nfn b() {}\n";
        let skip = test_lines(source).unwrap();
        assert_eq!(skip.into_iter().collect::<Vec<_>>(), vec![2, 3, 4, 5]);

        let nested =
            "fn a() {}\n    mod tests {\n        mod tests {\n        }\n    }\nfn b() {}\n";
        let skip = test_lines(nested).unwrap();
        assert!(skip.contains(&2) && skip.contains(&5));
    }

    #[test]
    fn summarizes_groups_and_uncovered_lines() {
        let root = unique_temp_dir(&std::env::temp_dir(), "coverage-summary-").unwrap();
        let write = |relative: &str, content: &str| {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        };
        let src = write(
            "src/lib.rs",
            "fn a() {}\nfn b() {}\nmod tests {\n    fn t() {}\n}\nfn c() {}\n",
        );
        let board = write("board/src/lib.rs", "fn a() {}\n");
        let sim = write("sim/src/lib.rs", "fn a() {}\n");
        let _ignored = write("board/src/bin/tool.rs", "fn a() {}\n");
        let report = format!(
            "SF:{}\nDA:1,1\nDA:2,0\nDA:4,0\nDA:6,0\nSF:{}\nDA:1,1\nSF:{}\nDA:1,0\nSF:{}\nDA:1,0\n",
            src.display(),
            board.display(),
            sim.display(),
            root.join("board/src/bin/tool.rs").display()
        );
        let text = summarize_text(&report, &root).unwrap();
        let expected = "\
Host Rust lines (excluding tests and board binaries)
src              1/3      33.3%
board/src        1/1     100.0%
sim/src          0/1       0.0%
Most uncovered lines
    2  src/lib.rs
    1  sim/src/lib.rs
    0  board/src/lib.rs
";
        assert_eq!(text, expected);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_group_is_an_error() {
        let root = unique_temp_dir(&std::env::temp_dir(), "coverage-summary-").unwrap();
        let path = root.join("src/lib.rs");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "fn a() {}\n").unwrap();
        let report = format!("SF:{}\nDA:1,1\n", path.display());
        let error = summarize_text(&report, &root).unwrap_err();
        assert!(error.contains("Missing coverage for board/src"), "{error}");
        fs::remove_dir_all(&root).unwrap();
    }
}
