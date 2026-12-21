//! Regenerate or check OpenDAC's locked Cargo and bundled third-party notices.

use crate::json::{self, Value};
use crate::util::root_dir;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TARGETS: &[(&str, &str)] = &[
    ("macOS", "aarch64-apple-darwin"),
    ("Windows", "x86_64-pc-windows-msvc"),
    ("Linux", "x86_64-unknown-linux-gnu"),
    ("Web", "wasm32-unknown-unknown"),
];
pub const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

const OBJC_LICENSE_FILES: &[(&str, &str)] = &[
    ("8852b424193ca41602281b3d7540d7c8ed51e49a", "LICENSE.md"),
    ("4fc083f1c6d6784577e38b0ee8dbd344481e2fd2", "LICENSE.txt"),
    ("5237cbf081d04ef75a1f6a207b4018e7c1ae7438", "LICENSE.txt"),
    ("e282618be4c3a3b9542957e0c8540e9588472ce8", "LICENSE.txt"),
    ("b4167b582b2f75f9a1be75495c41b765344fd03c", "LICENSE.md"),
    ("d7d2fa23ceaa5e6096c923b081040e5d81b3b9df", "LICENSE.md"),
    ("7b1abfd750a2cacaea71d6a56ecfb83cb7de560b", "LICENSE.md"),
    ("8d214f5477365ffcbcbb7de058c86ed9a518efb7", "LICENSE.md"),
];
const DISPATCH_RELEASE: (&str, &str, &str) = (
    "dispatch",
    "0.2.0",
    "82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748",
);
const HIDAPI_LICENSES: &[&str] = &[
    "etc/hidapi/LICENSE.txt",
    "etc/hidapi/LICENSE-bsd.txt",
    "etc/hidapi/LICENSE-orig.txt",
    "etc/hidapi/LICENSE-gpl3.txt",
];

#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub id: String,
    pub source: Option<String>,
    pub manifest_path: String,
    pub repository: Option<String>,
    pub license: Option<String>,
    pub license_file: Option<String>,
}

fn opt_string(object: &Value, key: &str) -> Result<Option<String>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("unexpected JSON type for {key}")),
    }
}

fn req_string(object: &Value, key: &str) -> Result<String, String> {
    opt_string(object, key)?.ok_or_else(|| format!("missing JSON field {key}"))
}

fn cargo_output(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

pub fn dependencies(target: &str, root: &Path) -> Result<Vec<Package>, String> {
    let metadata_text = cargo_output(
        root,
        "cargo",
        &[
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
        ],
    )?;
    let metadata = json::parse(&metadata_text)?;
    let tree = cargo_output(
        root,
        "cargo",
        &[
            "tree",
            "--locked",
            "--package",
            "echolab-sim",
            "--target",
            target,
            "--edges",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}",
            "--color",
            "never",
        ],
    )?;
    let mut packages: BTreeMap<(String, String), Vec<Package>> = BTreeMap::new();
    let rows = metadata
        .get("packages")
        .and_then(Value::as_array)
        .ok_or("missing Cargo metadata packages")?;
    for row in rows {
        let package = Package {
            name: req_string(row, "name")?,
            version: req_string(row, "version")?,
            id: req_string(row, "id")?,
            source: opt_string(row, "source")?,
            manifest_path: req_string(row, "manifest_path")?,
            repository: opt_string(row, "repository")?,
            license: opt_string(row, "license")?,
            license_file: opt_string(row, "license_file")?,
        };
        packages
            .entry((package.name.clone(), package.version.clone()))
            .or_default()
            .push(package);
    }
    let mut selected = BTreeSet::new();
    for line in tree.lines() {
        let mut parts = line.split_whitespace();
        let name = parts.next().ok_or("invalid cargo tree line")?;
        let version = parts.next().ok_or("invalid cargo tree line")?;
        selected.insert((
            name.to_string(),
            version.strip_prefix('v').unwrap_or(version).to_string(),
        ));
    }
    let mut workspace = BTreeSet::new();
    if let Some(members) = metadata.get("workspace_members").and_then(Value::as_array) {
        for member in members {
            if let Some(id) = member.as_str() {
                workspace.insert(id.to_string());
            }
        }
    }
    let mut result = Vec::new();
    for key in selected {
        let matches = packages.get(&key).ok_or_else(|| {
            format!(
                "Expected one Cargo metadata package for ('{}', '{}') on {target}",
                key.0, key.1
            )
        })?;
        if matches.len() != 1 {
            return Err(format!(
                "Expected one Cargo metadata package for ('{}', '{}') on {target}",
                key.0, key.1
            ));
        }
        let package = matches[0].clone();
        if workspace.contains(&package.id) {
            continue;
        }
        if package.source.as_deref() != Some(CRATES_IO) {
            return Err(format!(
                "Review the source for third-party package {}",
                package.id
            ));
        }
        result.push(package);
    }
    Ok(result)
}

pub fn normalize(raw: &str) -> String {
    raw.lines()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches('\n')
        .to_string()
}

fn notice_name_matches(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    for prefix in [
        "licenses",
        "licences",
        "license",
        "licence",
        "notices",
        "notice",
        "copying",
        "copyright",
        "unlicense",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with(['.', '_', '-']))
        {
            return true;
        }
    }
    false
}

pub struct NoticeContext {
    cache: BTreeMap<(String, String, String), (String, String)>,
}

impl Default for NoticeContext {
    fn default() -> Self {
        Self::new()
    }
}

impl NoticeContext {
    pub fn new() -> Self {
        Self {
            cache: BTreeMap::new(),
        }
    }

    pub fn upstream_notice(
        &mut self,
        repo: &str,
        commit: &str,
        filename: &str,
    ) -> Result<(String, String), String> {
        let key = (repo.to_string(), commit.to_string(), filename.to_string());
        if let Some(cached) = self.cache.get(&key) {
            return Ok(cached.clone());
        }
        let url = format!("https://raw.githubusercontent.com/{repo}/{commit}/{filename}");
        let output = Command::new("curl")
            .args(["-fsSL", "--max-time", "15", &url])
            .output()
            .map_err(|error| format!("could not fetch {url}: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "could not fetch {url}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let text = normalize(&String::from_utf8(output.stdout).map_err(|error| error.to_string())?);
        let value = (format!("[Upstream {filename}]({url})"), text);
        self.cache.insert(key, value.clone());
        Ok(value)
    }
}

fn add_directory_files(directory: &Path, paths: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(directory).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        if metadata.is_dir() {
            add_directory_files(&path, paths)?;
        } else if metadata.is_file() {
            paths.insert(path);
        }
    }
    Ok(())
}

pub fn package_notices(
    package: &Package,
    context: &mut NoticeContext,
) -> Result<Vec<(String, String)>, String> {
    let root = Path::new(&package.manifest_path)
        .parent()
        .ok_or("package manifest has no parent")?;
    let mut paths = BTreeSet::new();
    for entry in fs::read_dir(root).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_file() && notice_name_matches(&name) {
            paths.insert(path);
        } else if path.is_dir()
            && matches!(name.to_ascii_lowercase().as_str(), "license" | "licenses")
        {
            add_directory_files(&path, &mut paths)?;
        }
    }
    if let Some(license_file) = package
        .license_file
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        paths.insert(root.join(license_file));
    }
    if package.name == "hidapi" {
        for relative in HIDAPI_LICENSES {
            paths.insert(root.join(relative));
        }
    }
    if package.name == "tracing-core" {
        paths.insert(root.join("src/spin/LICENSE"));
    }
    let mut notices = Vec::new();
    for path in paths {
        let relative = path
            .strip_prefix(root)
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let text =
            fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        notices.push((format!("`{relative}`"), normalize(&text)));
    }
    if !notices.is_empty() {
        return Ok(notices);
    }
    let vcs = root.join(".cargo_vcs_info.json");
    let commit = if vcs.is_file() {
        let value = json::parse(&fs::read_to_string(&vcs).map_err(|error| error.to_string())?)?;
        Some(req_string(
            value.get("git").ok_or("missing git metadata")?,
            "sha1",
        )?)
    } else {
        None
    };
    if package.repository.as_deref() == Some("https://github.com/madsmtm/objc2")
        && let Some(commit) = commit.as_deref()
        && let Some((_, filename)) = OBJC_LICENSE_FILES.iter().find(|(sha, _)| *sha == commit)
    {
        notices.push(context.upstream_notice("madsmtm/objc2", commit, filename)?);
        if *filename == "LICENSE.md" {
            notices.push(context.upstream_notice(
                "madsmtm/objc2",
                "e282618be4c3a3b9542957e0c8540e9588472ce8",
                "LICENSE.txt",
            )?);
        }
        return Ok(notices);
    }
    if (
        package.name.as_str(),
        package.version.as_str(),
        commit.as_deref(),
    ) == (
        "dasp_sample",
        "0.11.0",
        Some("97c3bb9b2363c0b46ac1633858bf1054fd02a980"),
    ) {
        return Ok(vec![
            context.upstream_notice(
                "rustaudio/sample",
                "97c3bb9b2363c0b46ac1633858bf1054fd02a980",
                "LICENSE-APACHE",
            )?,
            context.upstream_notice(
                "rustaudio/sample",
                "97c3bb9b2363c0b46ac1633858bf1054fd02a980",
                "LICENSE-MIT",
            )?,
        ]);
    }
    if package.name == DISPATCH_RELEASE.0
        && package.version == DISPATCH_RELEASE.1
        && commit.as_deref() == Some(DISPATCH_RELEASE.2)
        && package.license.as_deref() == Some("MIT")
    {
        let (_, template) = context.upstream_notice(
            "spdx/license-list-data",
            "8a04f0303d95c4f932210b118588c662665bd383",
            "text/MIT.txt",
        )?;
        let permission = template
            .splitn(3, "\n\n")
            .nth(2)
            .ok_or("invalid SPDX MIT template")?
            .to_string();
        return Ok(vec![(
            "[SPDX MIT template](https://spdx.org/licenses/MIT.html)".to_string(),
            permission,
        )]);
    }
    Err(format!(
        "No license or notice text found for {} {}",
        package.name, package.version
    ))
}

pub fn render(root: &Path) -> Result<Vec<u8>, String> {
    let mut packages: BTreeMap<(String, String), Package> = BTreeMap::new();
    let mut platforms: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (platform, target) in TARGETS {
        for package in dependencies(target, root)? {
            let key = (package.name.clone(), package.version.clone());
            platforms
                .entry(key.clone())
                .or_default()
                .push((*platform).to_string());
            packages.insert(key, package);
        }
    }
    let mut text: Vec<String> = Vec::new();
    let mut notice_numbers: BTreeMap<String, usize> = BTreeMap::new();
    let reference = |notice: &str,
                     text: &mut Vec<String>,
                     numbers: &mut BTreeMap<String, usize>|
     -> Result<String, String> {
        if notice.is_empty() {
            return Err("Encountered an empty notice".into());
        }
        let number = if let Some(number) = numbers.get(notice) {
            *number
        } else {
            let number = text.len() + 1;
            numbers.insert(notice.to_string(), number);
            text.push(notice.to_string());
            number
        };
        Ok(format!("[{number}](#notice-{number})"))
    };
    let font_path = "sim/web/fonts/LICENSE";
    let font_text =
        normalize(&fs::read_to_string(root.join(font_path)).map_err(|error| error.to_string())?);
    let font = reference(&font_text, &mut text, &mut notice_numbers)?;
    let mut context = NoticeContext::new();
    let mut rows = Vec::new();
    for ((name, version), package) in &packages {
        let license_id = package.license.as_deref().unwrap_or("");
        let has_license_file = package
            .license_file
            .as_deref()
            .is_some_and(|value| !value.is_empty());
        if license_id.is_empty() && !has_license_file {
            return Err(format!("No declared license for {name} {version}"));
        }
        let notices = package_notices(package, &mut context)?;
        let mut refs = Vec::new();
        for (label, notice) in notices {
            let link = reference(&notice, &mut text, &mut notice_numbers)?;
            refs.push(format!("{label} {link}"));
        }
        let source = format!("https://static.crates.io/crates/{name}/{name}-{version}.crate");
        let license_cell = if license_id.is_empty() {
            "See license file"
        } else {
            license_id
        };
        let platform_list = platforms
            .get(&(name.clone(), version.clone()))
            .map(|items| items.join(", "))
            .unwrap_or_default();
        rows.push(format!(
            "| [{name} {version}]({source}) | `{license_cell}` | {platform_list} | {} |",
            refs.join(", ")
        ));
    }
    let mp3_dir = "board/vendor/pvmp3";
    let mp3_license_text = normalize(
        &fs::read_to_string(root.join(mp3_dir).join("LICENSE"))
            .map_err(|error| error.to_string())?,
    );
    let mp3_notice_text = normalize(
        &fs::read_to_string(root.join(mp3_dir).join("NOTICE"))
            .map_err(|error| error.to_string())?,
    );
    let mp3_license = reference(&mp3_license_text, &mut text, &mut notice_numbers)?;
    let mp3_notice = reference(&mp3_notice_text, &mut text, &mut notice_numbers)?;
    let mut lines: Vec<String> = vec![
        "# OpenDAC third-party notices".into(),
        String::new(),
        "Generated by `cargo run --offline --locked --quiet -p echolab-xtask -- third-party-notices` using locked Cargo".into(),
        "metadata and the emulator's target-specific Cargo dependency tree.".into(),
        "Regeneration may fetch crates and license files from pinned upstream revisions.".into(),
        "The inventory follows the emulator's normal and build dependencies, including".into(),
        "procedural macros, on the release targets below. System libraries and the".into(),
        "Rust toolchain are outside the Cargo inventory.".into(),
        String::new(),
    ];
    for (platform, target) in TARGETS {
        lines.push(format!("- {platform} (`{target}`)"));
    }
    lines.extend([
        String::new(),
        "## Bundled font".into(),
        String::new(),
        "Liberation Sans Bold (`LiberationSans-Bold.ttf`) is embedded in the emulator.".into(),
        format!("Its SIL Open Font License 1.1 and copyright notice are reproduced in {font}"),
        format!("from `{font_path}`."),
        String::new(),
        "## Release notes".into(),
        String::new(),
        "- `dispatch 0.2.0` declares MIT and lists Steven Sheldon as its author.".into(),
        "  The published archive and recorded upstream revision have no separate".into(),
        "  copyright or license notice. The permission text in the table is".into(),
        "  supplied from the SPDX MIT template.".into(),
        format!(
            "  [Recorded upstream revision `{}`](https://github.com/SSheldon/rust-dispatch/tree/{})",
            DISPATCH_RELEASE.2, DISPATCH_RELEASE.2
        ),
        "- The objc2 project flags uncertainty about redistribution of bindings".into(),
        "  derived from Apple SDKs.".into(),
        "  [Upstream license overview](https://github.com/madsmtm/objc2/blob/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md)".into(),
        "- The desktop builds compile bundled HIDAPI C sources. The HIDAPI".into(),
        "  license notice below identifies its three licensing options, including".into(),
        "  the BSD-style option. The Rust wrapper separately declares MIT.".into(),
        String::new(),
        "## Cargo dependency inventory".into(),
        String::new(),
        "| Package archive | Declared license | Targets | License and notice texts |".into(),
        "| --- | --- | --- | --- |".into(),
    ]);
    lines.extend(rows);
    lines.extend([
        String::new(),
        "## Nano firmware MP3 decoder".into(),
        String::new(),
        "The `live-player` firmware includes OpenDAC's adaptation of the PacketVideo".into(),
        "OpenCore MP3 decoder, vendored from microMP3. The Apache License 2.0".into(),
        format!("is reproduced in {mp3_license} from `{mp3_dir}/LICENSE`. The upstream"),
        format!("attribution and OpenDAC modification notice are reproduced in {mp3_notice}"),
        format!("from `{mp3_dir}/NOTICE`."),
        String::new(),
        "## License and notice texts".into(),
    ]);
    for (index, notice) in text.iter().enumerate() {
        let max_run = longest_tilde_run(notice);
        let fence = "~".repeat((max_run + 1).max(3));
        lines.extend([
            String::new(),
            format!("### Notice {}", index + 1),
            String::new(),
            format!("{fence}text"),
            notice.clone(),
            fence,
        ]);
    }
    let mut output = lines.join("\n");
    output.push('\n');
    Ok(output.into_bytes())
}

fn longest_tilde_run(text: &str) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for ch in text.chars() {
        if ch == '~' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest
}

pub fn cli(args: &[String]) -> i32 {
    let mut check = false;
    for arg in args {
        match arg.as_str() {
            "--check" => check = true,
            "-h" | "--help" => {
                println!("usage: third-party-notices [--check]");
                return 0;
            }
            other => {
                eprintln!("third-party-notices: unknown option {other}");
                return 2;
            }
        }
    }
    let root = root_dir();
    let output = root.join("THIRD_PARTY_NOTICES.md");
    let result = render(&root).and_then(|generated| {
        if check {
            let current = fs::read(&output).ok();
            if current.as_deref() != Some(generated.as_slice()) {
                return Err("THIRD_PARTY_NOTICES.md is stale; run `cargo run --offline --locked -p echolab-xtask -- third-party-notices`.\n".to_string());
            }
        } else {
            fs::write(&output, &generated).map_err(|error| error.to_string())?;
        }
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(error) => {
            if error.starts_with("THIRD_PARTY_NOTICES.md is stale") {
                eprint!("{error}");
            } else {
                eprintln!("Could not generate third-party notices: {error}");
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_filenames_and_normalization() {
        assert!(notice_name_matches("LICENSE-MIT"));
        assert!(notice_name_matches("license.txt"));
        assert!(notice_name_matches("COPYING"));
        assert!(notice_name_matches("notices.md"));
        assert!(!notice_name_matches("licensed.rs"));
        assert_eq!(normalize("a  \r\nb\t\n\n"), "a\nb");
        assert_eq!(longest_tilde_run("a ~~~ b ~~ c"), 3);
    }
}
