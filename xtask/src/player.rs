//! Offline build and check recipes for Cortex-M3 players.

use crate::nano::{self, PLAYER_PROFILE, SLOT};
use crate::package_hardware::{self, ARTIFACT_NAME};
use crate::util::{read_bounded, root_dir};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const TARGET: &str = "thumbv7m-none-eabi";
const BIN: &str = "player";
const FEATURES: &str = "audio-engine-output-irq";
const RUSTFLAGS: &str = "-Cllvm-args=-inline-threshold=15 -Cllvm-args=-unroll-threshold=12 -Cllvm-args=-enable-machine-outliner=always";

const USAGE: &str = "usage: player <build|check|bench-check|path> [--bench-gain|--split]
";

fn default_dir(root: &Path) -> PathBuf {
    root.join("target/player")
}

pub fn default_elf(root: &Path) -> PathBuf {
    linked_elf(&default_dir(root))
}

fn linked_elf(dir: &Path) -> PathBuf {
    dir.join(TARGET).join("release").join(BIN)
}

/// Firmware input for simulator tests. An explicit image can be an ELF or RX dump.
pub fn test_image() -> PathBuf {
    env::var_os("NANO_RX")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_elf(&root_dir()))
}

struct Recipe {
    root: PathBuf,
    dir: PathBuf,
    variant: Option<&'static str>,
}

impl Recipe {
    fn new(variant: Option<&'static str>) -> Self {
        let root = root_dir();
        let dir = env::var_os("CARGO_TARGET_DIR")
            .filter(|dir| !dir.is_empty())
            .map(|dir| root.join(dir))
            .unwrap_or_else(|| default_dir(&root));
        Self { root, dir, variant }
    }

    fn build_dir(&self) -> PathBuf {
        match self.variant {
            Some(name) => self.dir.join(name),
            None => self.dir.clone(),
        }
    }

    fn package_dir(&self) -> PathBuf {
        self.dir
            .join(format!("package-{}", self.variant.unwrap_or("output-irq")))
    }

    fn cargo(&self) -> Command {
        let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
        command.current_dir(&self.root);
        command.env_remove("CARGO_BUILD_TARGET");
        command.env("CARGO_TARGET_DIR", self.build_dir());
        command
    }

    fn compiler(&self, role: &str) -> Command {
        let mut command = self.cargo();
        if env::var_os("OPENDAC_PIN_PLAYER").is_some() {
            command.env(
                "RUSTC_WORKSPACE_WRAPPER",
                self.root.join("scripts/player-rustc.sh"),
            );
        }
        let mut features = format!("{FEATURES},{role}");
        if self.variant == Some("bench-gain") {
            features.push_str(",bench-gain");
        }
        let mut flags = env::var_os("RUSTFLAGS").unwrap_or_default();
        if !flags.is_empty() {
            flags.push(" ");
        }
        flags.push(RUSTFLAGS);
        command
            .env("RUSTFLAGS", flags)
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s")
            .env("CARGO_PROFILE_RELEASE_LTO", "true")
            .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "1")
            .args([
                "rustc",
                "--offline",
                "--locked",
                "--release",
                "-p",
                "opendac-board",
                "--bin",
                BIN,
                "--features",
                &features,
                "--target",
                TARGET,
                "--config",
                "profile.release.package.opendac.opt-level=\"z\"",
                "--config",
                "profile.release.package.opendac-board.opt-level=\"z\"",
                "--",
                "-C",
                "opt-level=z",
                "-C",
                // Firmware dispatches by function/data contents, never by unique
                // addresses. Fold identical RX sections without extra calls.
                "link-arg=--icf=all",
                "-C",
                "link-arg=--ignore-data-address-equality",
            ]);
        command
    }

    fn prepare_overlays(&self) -> Result<(), Failure> {
        use opendac::signal_store::{self, BYTES, EXTENT};
        run(Command::new("bash")
            .current_dir(&self.root)
            .arg("scripts/signal-overlay.sh")
            .arg("--build-player")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTC_WORKSPACE_WRAPPER"))?;
        let dir = self.root.join("target/signal-overlay");
        let mut store = vec![0; BYTES];
        let mut catalog = signal_store::MAGIC.to_vec();
        for (index, name) in ["sustained.bin", "finite.bin"].iter().enumerate() {
            let data = read_bounded(&dir.join(name), EXTENT)?;
            store[index * EXTENT..][..data.len()].copy_from_slice(&data);
            catalog.extend_from_slice(&(data.len() as u32).to_le_bytes());
            catalog.extend_from_slice(&signal_store::crc32(&data).to_le_bytes());
        }
        signal_store::validate(&catalog, &store).map_err(str::to_string)?;
        use opendac::playback_store as play;
        let mut screens = vec![0; play::BYTES];
        for (screen, file) in play::Screen::ALL
            .into_iter()
            .zip(["settings.bin", "eq.bin"])
        {
            let bytes = read_bounded(&dir.join(file), play::EXTENT)?;
            screens[screen.offset()..][..bytes.len()].copy_from_slice(&bytes);
        }
        let directory = play::directory(&screens).map_err(str::to_string)?;
        for (name, data) in [
            ("play_store", screens),
            ("directory", directory.to_vec()),
            ("store", store),
            ("catalog", catalog),
            ("header", nano::signal_header().to_vec()),
        ] {
            let path = dir.join(name);
            if std::fs::read(&path).ok().as_ref() != Some(&data) {
                std::fs::write(path, data).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn build(&self) -> Result<(), Failure> {
        self.prepare_overlays()?;
        let dir = self.build_dir();
        let worker_dir = dir.join("worker");
        run(self
            .compiler("cal-worker")
            .env("CARGO_TARGET_DIR", &worker_dir))?;
        let raw = read_bounded(&linked_elf(&worker_dir), 32 << 20)?;
        let worker = crate::split::Worker::parse(&raw)?;
        let script = worker.script();
        let path = dir.join(format!(
            "cal-{}.ld",
            crate::sha256::digest(script.as_bytes())
        ));
        std::fs::write(&path, script).map_err(|e| e.to_string())?;
        let mut compiler = self.compiler("split-player");
        for (name, value) in worker.definitions() {
            compiler
                .arg("-C")
                .arg(format!("link-arg=--defsym={name}={value}"));
        }
        compiler
            .arg("-C")
            .arg(format!("link-arg=-T{}", path.display()));
        run(&mut compiler)?;
        let elf = linked_elf(&dir);
        let mut player = read_bounded(&elf, 32 << 20)?;
        crate::split::seal(&mut player)?;
        worker.verify(&player)?;
        let sealed = elf.with_extension("sealed");
        std::fs::write(&sealed, player).map_err(|e| e.to_string())?;
        std::fs::rename(&sealed, &elf).map_err(|e| e.to_string())?;
        std::fs::write(elf.with_file_name("cal.elf"), raw).map_err(|e| e.to_string())?;
        self.verify_memory(&elf)
    }

    fn verify_memory(&self, elf: &Path) -> Result<(), Failure> {
        let raw = read_bounded(elf, 32 << 20)?;
        let worker = read_bounded(&elf.with_file_name("cal.elf"), 32 << 20)?;
        crate::split::Worker::parse(&worker)?.verify(&raw)?;
        let report = crate::memory::qualify(&raw, PLAYER_PROFILE)?;
        println!(
            "{}\n{}\nPASS: offline player memory layout",
            elf.display(),
            report.join("\n")
        );
        Ok(())
    }

    fn verify_candidate(&self) -> Result<(), Failure> {
        let dir = self.package_dir();
        let candidate = read_bounded(&dir.join(format!("{ARTIFACT_NAME}.candidate")), SLOT)?;
        let package_elf = read_bounded(&dir.join(format!("{ARTIFACT_NAME}.elf")), 32 << 20)?;
        let rx = nano::verify(&candidate, &package_elf, PLAYER_PROFILE)?;
        println!(
            "PASS: {PLAYER_PROFILE} candidate matches ELF, RX={} sha256={}",
            rx.len(),
            crate::sha256::digest(&rx)
        );
        Ok(())
    }

    fn check(&self, elf: &Path) -> Result<(), Failure> {
        self.verify_memory(elf)?;
        let mut audit = Command::new("node");
        audit
            .current_dir(&self.root)
            .arg("scripts/audit-player-panics.mjs");
        audit
            .arg("--split")
            .arg(elf)
            .arg(elf.with_file_name("cal.elf"));
        if self.variant.is_none() {
            let saved = crate::keep_firmware::keep(elf)?;
            println!("Player: {}", crate::keep_firmware::display_path(&saved));
        }
        run(&mut audit)?;

        for args in [
            &[
                "--test",
                "flac_decode",
                "--test",
                "mp3_decode",
                "--test",
                "usb_personalities",
            ][..],
            &["--lib", "sd::"],
        ] {
            run(self
                .cargo()
                .args([
                    "test",
                    "--offline",
                    "--locked",
                    "-p",
                    "opendac-board",
                    "--features",
                    FEATURES,
                ])
                .args(args))?;
        }

        for args in [
            &[
                "--test",
                "dual_core",
                "--test",
                "audible",
                "--test",
                "nano",
                "--test",
                "nano_endurance",
                "--test",
                "lifecycle",
                "--",
                "--ignored",
            ][..],
            &[
                "--lib",
                "nano::dual_tests::linked_core_b_serves_requests_and_publishes_pcm",
                "--",
                "--ignored",
                "--exact",
            ],
            &[
                "--test",
                "nano_sustained",
                "sustained_flac",
                "--",
                "--ignored",
                "--exact",
                "--nocapture",
            ],
        ] {
            run(self
                .cargo()
                .env("NANO_RX", elf)
                .args([
                    "test",
                    "--offline",
                    "--locked",
                    "--release",
                    "-p",
                    "opendac-sim",
                ])
                .args(args))?;
        }
        if self.variant.is_none()
            && env::var_os("OPENDAC_REFRESH_SIM").as_deref() != Some("0".as_ref())
        {
            run(Command::new("sh")
                .current_dir(&self.root)
                .arg("./scripts/refresh-native-sim.sh"))?;
        }
        Ok(())
    }

    fn bench_check(&self, elf: &Path) -> Result<(), Failure> {
        self.verify_memory(elf)?;
        package_hardware::package(elf, &self.package_dir(), &self.root)?;
        self.verify_candidate()?;
        let dir = self.package_dir();
        let candidate = read_bounded(&dir.join(format!("{ARTIFACT_NAME}.candidate")), SLOT)?;
        let raw = read_bounded(elf, 32 << 20)?;
        Ok(crate::loader::verify_split(&self.root, &raw, &candidate)?)
    }
}

enum Failure {
    Message(String),
    Exit(i32),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

fn run(command: &mut Command) -> Result<(), Failure> {
    let status = command
        .status()
        .map_err(|error| format!("could not run {:?}: {error}", command.get_program()))?;
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Exit(status.code().unwrap_or(1)))
    }
}

pub fn cli(args: &[String]) -> i32 {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(args.as_slice(), ["-h" | "--help"]) {
        print!("{USAGE}");
        return 0;
    }
    let (action, variant) = match args.as_slice() {
        [
            action @ ("build" | "check" | "bench-check" | "path"),
            rest @ ..,
        ] => {
            let variant = match rest {
                [] | ["--split"] => None,
                ["--bench-gain"] => Some("bench-gain"),
                _ => {
                    eprint!("{USAGE}");
                    return 2;
                }
            };
            (*action, variant)
        }
        _ => {
            eprint!("{USAGE}");
            return 2;
        }
    };
    let recipe = Recipe::new(variant);
    let elf = linked_elf(&recipe.build_dir());
    let result = match action {
        "build" => recipe.build(),
        "check" => recipe.check(&elf),
        "bench-check" => recipe.bench_check(&elf),
        "path" => {
            println!("{}", elf.display());
            Ok(())
        }
        _ => unreachable!(),
    };
    match result {
        Ok(()) => 0,
        Err(Failure::Exit(code)) => code,
        Err(Failure::Message(message)) => {
            eprintln!("player: {message}");
            1
        }
    }
}
