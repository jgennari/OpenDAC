"""Replay the linked Virtual Nano player with bounded offline checks."""

import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PLAYER_PROFILE = "menu152-player"
AUDIT_TIMEOUT = 300
REPLAY_TIMEOUT = 1800


def run(*args, **options):
    return subprocess.run(args, cwd=ROOT, check=True, **options)


def replay_scenarios(python, elf, run):
    profile = ("--profile", PLAYER_PROFILE)
    scenarios = (
        ("live_flac_verify.py", profile),
        ("live_wav_verify.py", profile),
        *(("live_flac_verify.py", (*profile, "--cadence", "--cd", "--sd-us", delay))
          for delay in ("1100", "2100", "3200")),
        ("live_flac_verify.py", (*profile, "--cadence", "--stop-during-decode", "--sd-us", "3150")),
        ("live_stop_verify.py", ("--tracks", "32")),
        ("live_mp3_verify.py", ()),
        ("live_usb_modes_verify.py", ()),
    )
    for script, options in scenarios:
        run(python, "-B", ROOT / "board/hello" / script, elf, *options, timeout=REPLAY_TIMEOUT)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--host-tests", action="store_true",
                        help="run the Virtual Nano host tests before replaying an already built ELF")
    args = parser.parse_args()
    python = sys.executable
    try:
        if args.host_tests:
            cargo = ("cargo", "test", "--offline", "--locked", "-p", "echolab-board",
                     "--features", "live-player")
            run(*cargo, "--test", "flac_decode", "--test", "mp3_decode", "--test", "usb_personalities")
            run(*cargo, "--lib", "sd::")
        run(python, "-B", ROOT / "scripts/verify-player-memory.py", args.elf, timeout=AUDIT_TIMEOUT)
        replay_scenarios(python, args.elf, run)
        for raw in sorted((ROOT / "target/ref").glob("NANO_*.img.raw")):
            if raw.is_file():
                run(python, "-B", ROOT / "board/image/loader_check.py", raw, args.elf,
                    "--profile", PLAYER_PROFILE, timeout=AUDIT_TIMEOUT)
        run(python, "-B", ROOT / "scripts/keep-firmware.py", PLAYER_PROFILE, args.elf)
    except (OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Virtual Nano verification failed: {error}\n")


if __name__ == "__main__":
    main()
