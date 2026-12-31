//! Offline build and check recipes for the unified Cortex-M3 player.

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

const USAGE: &str = "usage: player <build|check|bench-check|path> [--bench-gain]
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

    fn compiler(&self) -> Command {
        let mut command = self.cargo();
        if env::var_os("OPENDAC_PIN_PLAYER").is_some() {
            command.env(
                "RUSTC_WORKSPACE_WRAPPER",
                self.root.join("scripts/player-rustc.sh"),
            );
        }
        let features = if let Some(name) = self.variant {
            format!("{FEATURES},{name}")
        } else {
            FEATURES.into()
        };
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

    fn build(&self) -> Result<(), Failure> {
        run(&mut self.compiler())
    }

    fn verify_memory(&self, elf: &Path) -> Result<(), Failure> {
        let raw = read_bounded(elf, 32 << 20)?;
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
        let saved = crate::keep_firmware::keep(elf)?;
        println!("Player: {}", crate::keep_firmware::display_path(&saved));

        run(Command::new("node")
            .current_dir(&self.root)
            .arg("scripts/audit-player-panics.mjs")
            .arg(elf))?;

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
        if env::var_os("OPENDAC_REFRESH_SIM").as_deref() != Some("0".as_ref()) {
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
        let package_elf = self.package_dir().join(format!("{ARTIFACT_NAME}.elf"));
        run(Command::new("sh")
            .current_dir(&self.root)
            .arg("./scripts/bench-verify.sh")
            .arg("loader")
            .arg("--elf")
            .arg(package_elf))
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
                [] => None,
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
