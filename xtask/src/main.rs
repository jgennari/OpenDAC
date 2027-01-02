//! OpenDAC workspace task runner.

fn usage() -> &'static str {
    "usage: opendac-xtask <command> [options]\n\
\n\
commands:\n\
  nano <pack|unpack|verify|reference> ...\n\
  player <build|check|bench-check|path> [--bench-gain]\n\
  player-size <elf> [--baseline VERSION] [--snapshot | --budget-snapshot | --report PATH]\n\
  verify-memory <elf> [--profile player]\n\
  verify-loader --elf PATH [--data DIR]\n\
  verify-replay --elf PATH --receipt PATH [--reuse DIST] [--timings PATH]\n\
  package-hardware <elf> [--profile player] [--output-dir PATH]\n\
  package-player <version> [--elf PATH] [--dist PATH]\n\
  verify-player <version> <commit> [--dist PATH] [--output PATH]\n\
  package-simulator <version> [--dist PATH]\n\
  stage-release <version> <commit> [--web PATH] [--dist PATH] [--public PATH]\n\
  dist-manifest <directory> --version V --commit SHA --started EPOCH --finished EPOCH [options]\n\
  third-party-notices [--check]\n\
  recovery <stock IMAGE | boot-model | factory FOLDER [--retail IMAGE]>\n\
  coverage-summary <lcov>\n\
  keep-firmware <elf>\n\
  bench-power <csv_file> --pairs N --timeout-s SECONDS\n\
  measure-tone <capture> --baseline START END --steady START END --shutdown START END --silence-v V --silence-hold-s SECONDS\n\
  check-i2s-capture <capture> --rate 88200|96000 [--pcm FILE] [--silent-frames N] [--rate-tolerance-pct PCT] [--period-tolerance-pct PCT]\n\
  audio-baseline [--root PATH] [--release-dir PATH]\n\
  scope-wavs\n\
  prepare-nano-flac <source> <destination>\n"
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        eprint!("{}", usage());
        std::process::exit(2);
    };
    let rest = &args[1..];
    let code = match command {
        "player" => opendac_xtask::player::cli(rest),
        "nano" => opendac_xtask::nano::cli(rest),
        "player-size" => opendac_xtask::player_size::cli(rest),
        "verify-memory" => opendac_xtask::memory::cli(rest),
        "verify-loader" => opendac_xtask::loader::cli(rest),
        "package-hardware" => opendac_xtask::package_hardware::cli(rest),
        "package-player" => opendac_xtask::package_player::cli(rest),
        "verify-player" => opendac_xtask::stage_release::verify_cli(rest),
        "package-simulator" => opendac_xtask::package_simulator::cli(rest),
        "stage-release" => opendac_xtask::stage_release::cli(rest),
        "dist-manifest" => opendac_xtask::manifest::cli(rest),
        "third-party-notices" => opendac_xtask::notices::cli(rest),
        "recovery" => opendac_xtask::recovery::cli(rest),
        "verify-replay" => opendac_xtask::replay::cli(rest),
        "coverage-summary" => opendac_xtask::coverage::cli(rest),
        "keep-firmware" => opendac_xtask::keep_firmware::cli(rest),
        "bench-power" => opendac_xtask::power_bench::cli(rest),
        "measure-tone" => opendac_xtask::measure_tone::cli(rest),
        "check-i2s-capture" => opendac_xtask::check_i2s_capture::cli(rest),
        "audio-baseline" => opendac_xtask::audio_baseline::cli(rest),
        "scope-wavs" => opendac_xtask::scope_wavs::cli(rest),
        "prepare-nano-flac" => opendac_xtask::prepare_nano_flac::cli(rest),
        "-h" | "--help" | "help" => {
            print!("{}", usage());
            0
        }
        other => {
            eprintln!("opendac-xtask: unknown command {other:?}");
            eprint!("{}", usage());
            2
        }
    };
    std::process::exit(code);
}
