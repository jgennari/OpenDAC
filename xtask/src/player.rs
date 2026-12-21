//! Offline build and check recipes for the linked Cortex-M3 player.

use crate::live_package::{self, ARTIFACT_NAME};
use crate::nano::{self, HARDWARE_PLAYER_PROFILE, PLAYER_PROFILE, SLOT};
use crate::util::{read_bounded, root_dir};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const TARGET: &str = "thumbv7m-none-eabi";
const BIN: &str = "menu";
const FEATURES: &str = "audio-engine-output-irq";
const RUSTFLAGS: &str = "-Cllvm-args=-inline-threshold=10 -Cllvm-args=-unroll-threshold=12 -Cllvm-args=-enable-machine-outliner=always";

const USAGE: &str = "usage: player virtual <build|check|path>
       player hardware [build|check|bench-check|path] [--bench-gain]
       player hardware build --elf-only
";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Virtual,
    Hardware,
}

impl Target {
    fn name(self) -> &'static str {
        match self {
            Self::Virtual => "virtual",
            Self::Hardware => "hardware",
        }
    }

    fn default_dir(self, root: &Path) -> PathBuf {
        root.join("target/player").join(self.name())
    }

    pub fn default_elf(self, root: &Path) -> PathBuf {
        linked_elf(&self.default_dir(root))
    }

    fn profile(self) -> &'static str {
        match self {
            Self::Virtual => PLAYER_PROFILE,
            Self::Hardware => HARDWARE_PLAYER_PROFILE,
        }
    }
}

fn linked_elf(dir: &Path) -> PathBuf {
    dir.join(TARGET).join("release").join(BIN)
}

/// Firmware input for simulator tests. An explicit image can be an ELF or RX dump.
pub fn test_image() -> PathBuf {
    env::var_os("NANO_RX")
        .map(PathBuf::from)
        .unwrap_or_else(|| Target::Virtual.default_elf(&root_dir()))
}

struct Recipe {
    target: Target,
    root: PathBuf,
    dir: PathBuf,
    bench_gain: bool,
}

impl Recipe {
    fn new(target: Target, bench_gain: bool) -> Self {
        let root = root_dir();
        let dir = env::var_os("CARGO_TARGET_DIR")
            .filter(|dir| !dir.is_empty())
            .map(|dir| root.join(dir))
            .unwrap_or_else(|| target.default_dir(&root));
        Self {
            target,
            root,
            dir,
            bench_gain,
        }
    }

    fn build_dir(&self) -> PathBuf {
        if self.bench_gain {
            self.dir.join("bench-gain")
        } else {
            self.dir.clone()
        }
    }

    fn package_dir(&self) -> PathBuf {
        self.dir.join(if self.bench_gain {
            "package-bench-gain"
        } else {
            "package-output-irq"
        })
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
        let features = if self.bench_gain {
            format!("{FEATURES},bench-gain")
        } else {
            FEATURES.into()
        };
        let board_opt = match self.target {
            Target::Virtual => {
                command.env("ECHOLAB_VIRTUAL_NANO_IRQ", "1");
                let mut flags = env::var_os("RUSTFLAGS").unwrap_or_default();
                if !flags.is_empty() {
                    flags.push(" ");
                }
                flags.push(RUSTFLAGS);
                command.env("RUSTFLAGS", flags);
                "profile.release.package.echolab-board.opt-level=\"z\""
            }
            Target::Hardware => {
                command.env_remove("ECHOLAB_VIRTUAL_NANO_IRQ");
                command.env("RUSTFLAGS", RUSTFLAGS);
                "profile.release.package.echolab-board.opt-level=3"
            }
        };
        command
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s")
            .env("CARGO_PROFILE_RELEASE_LTO", "true")
            .args([
                "rustc",
                "--offline",
                "--locked",
                "--release",
                "-p",
                "echolab-board",
                "--bin",
                BIN,
                "--features",
                &features,
                "--target",
                TARGET,
                "--config",
                "profile.release.package.echolab.opt-level=\"z\"",
                "--config",
                board_opt,
                "--",
                "-C",
                "opt-level=z",
                "-C",
                "link-arg=--icf=safe",
            ]);
        command
    }

    fn build(&self, elf: &Path, elf_only: bool) -> Result<(), Failure> {
        run(&mut self.compiler())?;
        if self.target == Target::Hardware && !elf_only {
            self.verify_memory(elf)?;
            live_package::package(elf, &self.package_dir(), &self.root)?;
            self.verify_candidate()?;
        }
        Ok(())
    }

    fn verify_memory(&self, elf: &Path) -> Result<(), Failure> {
        let raw = read_bounded(elf, 32 << 20)?;
        let report = crate::memory::qualify(&raw, self.target.profile())?;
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
        let profile = self.target.profile();
        let rx = nano::verify(&candidate, &package_elf, profile)?;
        println!(
            "PASS: {profile} candidate matches ELF, RX={} sha256={}",
            rx.len(),
            crate::sha256::digest(&rx)
        );
        Ok(())
    }

    fn check_hardware(&self, bench: bool) -> Result<(), Failure> {
        let elf = self.package_dir().join(format!("{ARTIFACT_NAME}.elf"));
        self.verify_memory(&elf)?;
        self.verify_candidate()?;
        if bench {
            run(Command::new("sh")
                .current_dir(&self.root)
                .arg("./scripts/bench-verify.sh")
                .arg("loader")
                .arg("--elf")
                .arg(elf))?;
        }
        Ok(())
    }

    fn check_virtual(&self, elf: &Path) -> Result<(), Failure> {
        self.verify_memory(elf)?;
        let saved = crate::keep_firmware::keep(self.target.profile(), elf)?;
        println!(
            "Virtual Nano: {}",
            crate::keep_firmware::display_path(&saved)
        );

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
                    "echolab-board",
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
                    "echolab-sim",
                ])
                .args(args))?;
        }
        if env::var_os("ECHOLAB_REFRESH_SIM").as_deref() != Some("0".as_ref()) {
            run(Command::new("sh")
                .current_dir(&self.root)
                .arg("./scripts/refresh-native-sim.sh"))?;
        }
        Ok(())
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
    let (target, action, option) = match args.as_slice() {
        ["virtual", action @ ("build" | "check" | "path")] => (Target::Virtual, *action, ""),
        ["hardware"] => (Target::Hardware, "build", ""),
        [
            "hardware",
            action @ ("build" | "check" | "bench-check" | "path"),
        ] => (Target::Hardware, *action, ""),
        [
            "hardware",
            action @ ("build" | "check" | "bench-check" | "path"),
            "--bench-gain",
        ] => (Target::Hardware, *action, "--bench-gain"),
        ["hardware", "build", "--elf-only"] => (Target::Hardware, "build", "--elf-only"),
        _ => {
            eprint!("{USAGE}");
            return 2;
        }
    };
    let recipe = Recipe::new(target, option == "--bench-gain");
    let elf = linked_elf(&recipe.build_dir());
    let result = match action {
        "build" => recipe.build(&elf, option == "--elf-only"),
        "check" if target == Target::Virtual => recipe.check_virtual(&elf),
        "check" | "bench-check" => recipe.check_hardware(action == "bench-check"),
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
