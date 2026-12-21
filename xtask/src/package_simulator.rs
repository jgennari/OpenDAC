//! Build, smoke-test, and archive the native emulator for the current host.

use crate::package_player::valid_version;
use crate::sha256::digest;
use crate::util::{root_dir, unique_temp_dir};
use crate::zip::{TarMember, ZipEntry, write_tar_gz, write_zip};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub type Runner<'a> =
    dyn FnMut(&str, &[OsString], &[(String, String)]) -> Result<String, String> + 'a;

fn host_system() -> String {
    match std::env::consts::OS {
        "macos" => "Darwin".into(),
        "linux" => "Linux".into(),
        "windows" => "Windows".into(),
        other => other.into(),
    }
}

fn host_machine() -> String {
    match std::env::consts::ARCH {
        "aarch64" => {
            if cfg!(target_os = "macos") {
                "arm64".into()
            } else {
                "aarch64".into()
            }
        }
        other => other.into(),
    }
}

fn execute(
    root: &Path,
    program: &str,
    args: &[OsString],
    envs: &[(String, String)],
) -> Result<String, String> {
    let mut command = Command::new(program);
    command.args(args).current_dir(root);
    for (key, value) in envs {
        command.env(key, value);
    }
    let output = command
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{program} failed: {}", stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn os_args(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn copy_file(source: &Path, destination: &Path) -> Result<(), String> {
    fs::copy(source, destination).map_err(|error| format!("{}: {error}", source.display()))?;
    let permissions = fs::metadata(source)
        .map_err(|error| error.to_string())?
        .permissions();
    fs::set_permissions(destination, permissions).map_err(|error| error.to_string())?;
    Ok(())
}

fn replace_file(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    if destination.exists() {
        fs::remove_file(destination).map_err(|error| error.to_string())?;
    }
    fs::rename(source, destination).map_err(|error| format!("{}: {error}", destination.display()))
}

#[cfg(unix)]
fn file_mode(path: &Path) -> Result<u32, String> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::metadata(path)
        .map_err(|error| error.to_string())?
        .permissions()
        .mode()
        & 0o777)
}

#[cfg(not(unix))]
fn file_mode(_path: &Path) -> Result<u32, String> {
    Ok(0o644)
}

fn set_plist_string(text: &str, key: &str, value: &str) -> Result<String, String> {
    let key_tag = format!("<key>{key}</key>");
    let key_pos = text
        .find(&key_tag)
        .ok_or_else(|| format!("missing plist key {key}"))?
        + key_tag.len();
    let rest = &text[key_pos..];
    let start_rel = rest
        .find("<string>")
        .ok_or_else(|| format!("missing plist string {key}"))?;
    let content_start = key_pos + start_rel + "<string>".len();
    let end_rel = text[content_start..]
        .find("</string>")
        .ok_or_else(|| format!("unterminated plist string {key}"))?;
    Ok(format!(
        "{}{}{}",
        &text[..content_start],
        value,
        &text[content_start + end_rel..]
    ))
}

fn sorted_children(stage: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(stage).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        entries.push((
            entry.file_name().to_string_lossy().into_owned(),
            entry.path(),
        ));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(entries)
}

pub fn package_with(
    version: &str,
    dist: &Path,
    root: &Path,
    system: &str,
    machine: &str,
    target: &Path,
    runner: &mut Runner<'_>,
) -> Result<PathBuf, String> {
    let machine = machine.to_lowercase();
    let arch = match machine.as_str() {
        "amd64" => "x86_64".to_string(),
        "aarch64" => "arm64".to_string(),
        other => other.to_string(),
    };
    if !matches!(system, "Darwin" | "Linux" | "Windows")
        || !matches!(arch.as_str(), "arm64" | "x86_64")
    {
        return Err(format!("Unsupported packaging host: {system} {machine}"));
    }
    let target_text = target.to_string_lossy().into_owned();
    let envs = vec![("CARGO_TARGET_DIR".to_string(), target_text)];
    let os_name = match system {
        "Darwin" => "macos",
        "Linux" => "linux",
        _ => "windows",
    };
    let stem = format!("opendac-simulator-{os_name}-{arch}-{version}");
    let archive = format!(
        "{stem}{}",
        if system == "Linux" { ".tar.gz" } else { ".zip" }
    );
    fs::create_dir_all(dist).map_err(|error| format!("{}: {error}", dist.display()))?;
    let temporary = unique_temp_dir(dist, ".emulator-")?;
    let result = (|| -> Result<(), String> {
        let stage = temporary.join(&stem);
        fs::create_dir(&stage).map_err(|error| error.to_string())?;
        copy_file(
            &root.join("sim/web/fonts/LICENSE"),
            &stage.join("LIBERATION-FONTS-LICENSE.txt"),
        )?;
        for name in ["LICENSE", "THIRD_PARTY_NOTICES.md"] {
            let source = root.join(name);
            if source.is_file() {
                copy_file(&source, &stage.join(name))?;
            }
        }
        if system == "Darwin" {
            runner(
                "sh",
                &[root.join("scripts/mac-app.sh").into_os_string()],
                &envs,
            )?;
            let app = target.join("release/OpenDAC.app");
            let actual = runner(
                "lipo",
                &[
                    "-archs".into(),
                    app.join("Contents/MacOS/echolab-sim").into_os_string(),
                ],
                &[],
            )?
            .trim()
            .to_string();
            if actual != arch {
                return Err(format!("Unexpected emulator architecture: {actual}"));
            }
            let bundled_app = stage.join("OpenDAC.app");
            runner(
                "ditto",
                &[app.into_os_string(), bundled_app.clone().into_os_string()],
                &[],
            )?;
            let info = bundled_app.join("Contents/Info.plist");
            let text = fs::read_to_string(&info).map_err(|error| error.to_string())?;
            let version_value = version.strip_prefix('v').unwrap_or(version);
            let text = set_plist_string(&text, "CFBundleShortVersionString", version_value)?;
            let text = set_plist_string(&text, "CFBundleVersion", version_value)?;
            fs::write(&info, text.as_bytes()).map_err(|error| error.to_string())?;
            runner(
                "plutil",
                &[OsString::from("-lint"), info.clone().into_os_string()],
                &[],
            )?;
            runner(
                "codesign",
                &[
                    OsString::from("--force"),
                    OsString::from("--sign"),
                    OsString::from("-"),
                    bundled_app.into_os_string(),
                ],
                &[],
            )?;
            let archive_path = temporary.join(&archive);
            runner(
                "ditto",
                &[
                    OsString::from("-c"),
                    OsString::from("-k"),
                    OsString::from("--keepParent"),
                    stage.clone().into_os_string(),
                    archive_path.clone().into_os_string(),
                ],
                &[],
            )?;
            let extracted = temporary.join("extracted");
            runner(
                "ditto",
                &[
                    OsString::from("-x"),
                    OsString::from("-k"),
                    archive_path.into_os_string(),
                    extracted.clone().into_os_string(),
                ],
                &[],
            )?;
            runner(
                "codesign",
                &[
                    OsString::from("--verify"),
                    OsString::from("--strict"),
                    extracted.join(&stem).join("OpenDAC.app").into_os_string(),
                ],
                &[],
            )?;
        } else {
            runner(
                "cargo",
                &os_args(&["build", "--locked", "--release", "-p", "echolab-sim"]),
                &envs,
            )?;
            let suffix = if system == "Windows" { ".exe" } else { "" };
            let executable = target.join(format!("release/echolab-sim{suffix}"));
            let binary = stage.join(format!("{stem}{suffix}"));
            copy_file(&executable, &binary)?;
            runner(&binary.to_string_lossy(), &os_args(&["--help"]), &[])?;
            if system == "Linux" {
                let mut members = vec![TarMember {
                    path: stem.clone(),
                    data: Vec::new(),
                    mode: file_mode(&stage)?,
                    directory: true,
                }];
                for (name, path) in sorted_children(&stage)? {
                    let data = fs::read(&path).map_err(|error| error.to_string())?;
                    let mode = file_mode(&path)?;
                    members.push(TarMember {
                        path: format!("{stem}/{name}"),
                        data,
                        mode,
                        directory: false,
                    });
                }
                fs::write(temporary.join(&archive), write_tar_gz(&members))
                    .map_err(|error| error.to_string())?;
            } else {
                let mut entries = Vec::new();
                for (name, path) in sorted_children(&stage)? {
                    let data = fs::read(&path).map_err(|error| error.to_string())?;
                    let size = data.len() as u32;
                    let mode = 0o100000 | file_mode(&path)?;
                    entries.push(ZipEntry {
                        name: format!("{stem}/{name}"),
                        data,
                        mode,
                        file_size: size,
                    });
                }
                fs::write(temporary.join(&archive), write_zip(&entries))
                    .map_err(|error| error.to_string())?;
            }
        }
        let archive_bytes =
            fs::read(temporary.join(&archive)).map_err(|error| error.to_string())?;
        let digest_hex = digest(&archive_bytes);
        let checksum = format!("{archive}.sha256");
        fs::write(
            temporary.join(&checksum),
            format!("{digest_hex}  {archive}\n").as_bytes(),
        )
        .map_err(|error| error.to_string())?;
        replace_file(&temporary.join(&archive), &dist.join(&archive))?;
        replace_file(&temporary.join(&checksum), &dist.join(&checksum))?;
        Ok(())
    })();
    let cleanup = fs::remove_dir_all(&temporary);
    result?;
    cleanup.map_err(|error| error.to_string())?;
    println!("{}", dist.join(&archive).display());
    Ok(dist.join(&archive))
}

pub fn package(version: &str, dist: &Path) -> Result<PathBuf, String> {
    let root = root_dir();
    let target = crate::util::resolve_path(
        &root.join(std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into())),
    );
    let system = host_system();
    let machine = host_machine();
    let root_for_runner = root.clone();
    let mut runner = move |program: &str, args: &[OsString], envs: &[(String, String)]| {
        execute(&root_for_runner, program, args, envs)
    };
    package_with(
        version,
        dist,
        &root,
        &system,
        &machine,
        &target,
        &mut runner,
    )
}

pub fn cli(args: &[String]) -> i32 {
    let mut version: Option<String> = None;
    let mut dist: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--dist" {
            index += 1;
            match args.get(index) {
                Some(value) => dist = Some(PathBuf::from(value)),
                None => {
                    eprintln!("package-simulator: --dist requires a value");
                    return 2;
                }
            }
        } else if let Some(value) = arg.strip_prefix("--dist=") {
            dist = Some(PathBuf::from(value));
        } else if arg == "-h" || arg == "--help" {
            println!("usage: package-simulator <version> [--dist PATH]");
            return 0;
        } else if arg.starts_with('-') {
            eprintln!("package-simulator: unknown option {arg}");
            return 2;
        } else if version.is_none() {
            version = Some(arg.clone());
        } else {
            eprintln!("package-simulator: unexpected argument {arg}");
            return 2;
        }
        index += 1;
    }
    let Some(version) = version else {
        eprintln!("package-simulator: missing version");
        return 2;
    };
    if !valid_version(&version) {
        eprintln!("package-simulator: expected vMAJOR.MINOR.PATCH");
        return 2;
    }
    let root = root_dir();
    let dist = crate::util::resolve_path(&dist.unwrap_or_else(|| root.join("target/dist")));
    if let Err(error) = package(&version, &dist) {
        eprintln!("{error}");
        return 1;
    }
    0
}
