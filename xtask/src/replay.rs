//! Linked-ELF playback verification and private local receipt reuse.

use crate::{json, memory, sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const PROFILE: &str = crate::nano::HARDWARE_PLAYER_PROFILE;
const ELF: &str = "firmware/opendac-hardware.elf";
const RECEIPT: &str = "firmware/opendac-hardware.replay.json";
const SCENARIOS: [(&str, &str, &str); 4] = [
    (
        "hardware-output",
        "audible",
        "device_ep0_enumerates_and_ntc1_modes_round_trip",
    ),
    (
        "hardware-irq-restart",
        "dual_core",
        "linked_irq_full_volume_restart_matches_ffmpeg",
    ),
    (
        "hardware-irq-unmute",
        "audible",
        "linked_mode2_unmute_readback_fault_retires_silent",
    ),
    (
        "hardware-irq-stuck",
        "audible",
        "linked_mode2_stuck_dma_quarantines_and_mutes",
    ),
];

fn digest(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hash = sha256::Sha256::new();
    let mut block = [0; 32 * 1024];
    loop {
        let count = file.read(&mut block).map_err(|e| e.to_string())?;
        if count == 0 {
            return Ok(hash.finalize_hex());
        }
        hash.update(&block[..count]);
    }
}

fn build_tests(root: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(root)
        .args([
            "test",
            "--offline",
            "--locked",
            "--release",
            "-p",
            "echolab-sim",
            "--test",
            "audible",
            "--test",
            "dual_core",
            "--no-run",
            "--message-format=json",
        ])
        .output()
        .map_err(|e| format!("launch Cargo: {e}"))?;
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        return Err(format!("build replay tests: {}", output.status));
    }
    let stdout = std::str::from_utf8(&output.stdout).map_err(|e| e.to_string())?;
    let mut tests = BTreeMap::new();
    for line in stdout.lines() {
        let message = json::parse(line)?;
        if let Some(name) = message
            .get("target")
            .and_then(|target| target.get("name"))
            .and_then(json::Value::as_str)
            .filter(|name| matches!(*name, "audible" | "dual_core"))
            && let Some(path) = message.get("executable").and_then(json::Value::as_str)
            && tests.insert(name.to_owned(), PathBuf::from(path)).is_some()
        {
            return Err(format!("Cargo returned duplicate replay test {name}"));
        }
    }
    for (_, target, _) in SCENARIOS {
        if !tests.contains_key(target) {
            return Err(format!("Cargo did not build replay test {target}"));
        }
    }
    Ok(tests)
}

fn source_inputs(root: &Path) -> Result<BTreeMap<String, String>, String> {
    fn collect(
        root: &Path,
        directory: &Path,
        inputs: &mut BTreeMap<String, String>,
    ) -> Result<(), String> {
        for entry in fs::read_dir(root.join(directory)).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let relative = directory.join(entry.file_name());
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                collect(root, &relative, inputs)?;
            } else if relative.extension().is_some_and(|ext| ext == "rs") {
                let name = relative.to_str().ok_or("non-UTF-8 replay source path")?;
                inputs.insert(name.into(), digest(&entry.path())?);
            }
        }
        Ok(())
    }
    let mut inputs = BTreeMap::new();
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "sim/Cargo.toml",
        "thumb/Cargo.toml",
        "xtask/Cargo.toml",
        "scripts/bench-verify.sh",
        "scripts/build-dist.sh",
        "sim/tests/audible.rs",
        "sim/tests/dual_core.rs",
        "sim/tests/common/replay.rs",
        "sim/src/nano/testdata/restart-96000-24.flac",
        "sim/src/nano/testdata/restart-96000-24.s32le",
        "sim/src/nano/testdata/audible96.flac",
        "sim/src/nano/testdata/replay-96000-24.flac",
        "xtask/src/replay.rs",
        "xtask/src/memory.rs",
        "xtask/src/elf.rs",
        "xtask/src/json.rs",
        "xtask/src/sha256.rs",
    ] {
        inputs.insert(name.into(), digest(&root.join(name))?);
    }
    for directory in ["src", "sim/src", "thumb/src"] {
        collect(root, Path::new(directory), &mut inputs)?;
    }
    Ok(inputs)
}

fn identity(
    elf: &Path,
    tests: &BTreeMap<String, PathBuf>,
    inputs: BTreeMap<String, String>,
) -> Result<String, String> {
    use json::Node::{Array, Object, Str, UInt};
    let inputs = inputs
        .into_iter()
        .map(|(path, hash)| (path, Str(hash)))
        .collect();
    let executables = tests
        .iter()
        .map(|(name, path)| Ok((name.clone(), Str(digest(path)?))))
        .collect::<Result<_, String>>()?;
    // The Cargo artifacts bind the actual simulator, embedded fixtures and
    // compiler output. Also bind the source of the receipt and its policy.
    json::pretty(
        &json::Node::object([
            ("schema", UInt(2)),
            ("profile", Str(PROFILE.into())),
            ("elf_sha256", Str(digest(elf)?)),
            (
                "host",
                Str(format!(
                    "{}-{}",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                )),
            ),
            (
                "checks",
                Array(
                    SCENARIOS
                        .iter()
                        .map(|(name, target, test)| {
                            json::Node::object([
                                ("name", Str((*name).into())),
                                ("target", Str((*target).into())),
                                ("test", Str((*test).into())),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("inputs", Object(inputs)),
            ("executables", Object(executables)),
        ]),
        2,
    )
    .map(|mut text| {
        text.push('\n');
        text
    })
}

#[cfg(unix)]
fn trusted(path: &Path, directory: bool) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // SAFETY: geteuid has no arguments or preconditions.
    if (if directory {
        !meta.is_dir()
    } else {
        !meta.is_file()
    }) || meta.uid() != unsafe { geteuid() }
        || meta.mode() & 0o022 != 0
    {
        return Err(format!("untrusted local build path {}", path.display()));
    }
    Ok(())
}

#[cfg(not(unix))]
fn trusted(_path: &Path, _directory: bool) -> Result<(), String> {
    Err("private replay receipts require Unix file ownership and permissions".into())
}

fn record(path: &Path) -> Result<String, String> {
    trusted(path, false)?;
    const LIMIT: u64 = 1024 * 1024;
    let mut data = String::new();
    File::open(path)
        .map_err(|e| e.to_string())?
        .take(LIMIT + 1)
        .read_to_string(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > LIMIT {
        return Err(format!("oversized record {}", path.display()));
    }
    Ok(data)
}

fn require_entry(
    parent: &json::Value,
    list: &str,
    key: &str,
    name: &str,
    value: &str,
    expected: &str,
) -> Result<(), String> {
    let entries = parent
        .get(list)
        .and_then(json::Value::as_array)
        .ok_or_else(|| format!("missing manifest {list}"))?;
    let matches: Vec<_> = entries
        .iter()
        .filter(|entry| entry.get(key).and_then(json::Value::as_str) == Some(name))
        .map(|entry| entry.get(value).and_then(json::Value::as_str))
        .collect();
    if matches != [Some(expected)] {
        return Err(format!("invalid manifest {list} entry for {name}"));
    }
    Ok(())
}

fn reuse(bundle: &Path, captured: &str) -> Result<(), String> {
    let parent = bundle.parent().ok_or("expected a bundle parent")?;
    for directory in [parent, bundle, &bundle.join("firmware")] {
        trusted(directory, true)?;
    }
    let manifest = json::parse(&record(&bundle.join("manifest.json"))?)?;
    let verification = manifest.get("verification").ok_or("missing verification")?;
    if manifest.get("schema").and_then(json::Value::as_f64) != Some(1.0)
        || verification.get("status").and_then(json::Value::as_str) != Some("passed")
    {
        return Err("prior bundle lacks successful verification".into());
    }
    for (name, _, _) in SCENARIOS {
        require_entry(verification, "checks", "name", name, "status", "passed")?;
    }
    let previous = record(&bundle.join(RECEIPT))?;
    let published = bundle.join(ELF);
    trusted(&published, false)?;
    let published_hash = digest(&published)?;
    for (name, hash) in [
        (ELF, published_hash.as_str()),
        (RECEIPT, &sha256::digest(previous.as_bytes())),
    ] {
        require_entry(&manifest, "artifacts", "path", name, "sha256", hash)?;
    }
    let current = json::parse(captured)?;
    if previous != captured
        || current.get("elf_sha256").and_then(json::Value::as_str) != Some(&published_hash)
    {
        return Err("hardware replay identity changed; run without REUSE_HARDWARE_REPLAY".into());
    }
    Ok(())
}

fn publish(receipt: &Path, content: &str) -> Result<(), String> {
    let directory = receipt
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    trusted(directory, true)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let temporary = directory.join(format!(".replay-{}-{stamp}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        fs::hard_link(&temporary, receipt)
    })();
    let cleanup = fs::remove_file(&temporary);
    result
        .and(cleanup)
        .map_err(|e| format!("{}: {e}", receipt.display()))
}

fn execute(
    elf: &Path,
    receipt: &Path,
    bundle: Option<&Path>,
    timings: Option<&Path>,
) -> Result<(), String> {
    if !matches!(fs::symlink_metadata(receipt), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(format!(
            "receipt already exists or is inaccessible: {}",
            receipt.display()
        ));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");
    let firmware = fs::read(elf).map_err(|e| format!("{}: {e}", elf.display()))?;
    memory::qualify(&firmware, PROFILE)?;
    let inputs = source_inputs(root)?;
    let tests = build_tests(root)?;
    if source_inputs(root)? != inputs {
        return Err("hardware replay sources changed while building the verifier".into());
    }
    let captured = identity(elf, &tests, inputs)?;
    if json::parse(&captured)?
        .get("elf_sha256")
        .and_then(json::Value::as_str)
        != Some(&sha256::digest(&firmware))
    {
        return Err("ELF changed while preparing the replay".into());
    }
    let mut records = String::new();
    if let Some(bundle) = bundle {
        reuse(bundle, &captured)?;
    } else {
        for (name, target, test) in SCENARIOS {
            let started = Instant::now();
            println!("==> verify: {name}");
            let run = Command::new(&tests[target])
                .current_dir(root)
                .env("NANO_RX", elf)
                .args([
                    test,
                    "--ignored",
                    "--exact",
                    "--format",
                    "pretty",
                    "--color",
                    "never",
                    "--nocapture",
                ])
                .output()
                .map_err(|e| format!("launch {name}: {e}"))?;
            let stdout = String::from_utf8_lossy(&run.stdout);
            print!("{stdout}");
            eprint!("{}", String::from_utf8_lossy(&run.stderr));
            if !run.status.success()
                || !stdout
                    .lines()
                    .any(|line| line == format!("test {test} ... ok"))
            {
                return Err(format!("{name} did not pass ({})", run.status));
            }
            records.push_str(&format!(
                "{name}\tpassed\t{}\n",
                started.elapsed().as_secs()
            ));
        }
    }
    if identity(elf, &tests, source_inputs(root)?)? != captured {
        return Err("hardware replay inputs changed during verification".into());
    }
    if let Some(timings) = timings {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(timings)
            .and_then(|mut out| out.write_all(records.as_bytes()))
            .map_err(|e| format!("{}: {e}", timings.display()))?;
    }
    publish(receipt, &captured)?;
    if bundle.is_some() {
        println!("Reused matching private hardware replay");
    }
    Ok(())
}

pub fn cli(args: &[String]) -> i32 {
    let mut paths = BTreeMap::new();
    let mut pairs = args.chunks_exact(2);
    for pair in &mut pairs {
        if !matches!(
            pair[0].as_str(),
            "--elf" | "--receipt" | "--reuse" | "--timings"
        ) || pair[1].is_empty()
            || paths
                .insert(pair[0].as_str(), Path::new(&pair[1]))
                .is_some()
        {
            return usage();
        }
    }
    let (Some(elf), Some(receipt)) = (paths.get("--elf"), paths.get("--receipt")) else {
        return usage();
    };
    if !pairs.remainder().is_empty() {
        return usage();
    }
    if !cfg!(unix) {
        eprintln!("verify-replay: skipped: private receipts require Unix file permissions");
        return 77;
    }
    let elf = match fs::canonicalize(elf) {
        Ok(path) => path,
        Err(e) => {
            eprintln!("verify-replay: {}: {e}", elf.display());
            return 1;
        }
    };
    match execute(
        &elf,
        receipt,
        paths.get("--reuse").copied(),
        paths.get("--timings").copied(),
    ) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("verify-replay: {e}");
            1
        }
    }
}

fn usage() -> i32 {
    eprintln!("usage: verify-replay --elf PATH --receipt PATH [--reuse DIST] [--timings PATH]");
    2
}
