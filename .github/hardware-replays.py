"""Run independent CI replays against one runner-local hardware link output."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys

PROFILE = "menu192-native"
REPLAYS = (
    ("codec IRQ restart", "live_engine_irq_verify.py", "--codec-irq", "--restart"),
    ("output profiles", "live_output_profile_verify.py"),
    ("delayed unmute", "live_engine_irq_verify.py", "--unmute-delay-ms", "10"),
    ("unmute deadline fault", "live_engine_irq_verify.py", "--fault", "unmute-deadline"),
    ("unmute fault", "live_engine_irq_verify.py", "--codec-irq", "--fault", "unmute"),
    ("stuck codec fault", "live_engine_irq_verify.py", "--codec-irq", "--fault", "stuck"),
)


def replay(elf, scenario):
    name, script, *args = scenario
    print(f"Starting {name}", flush=True)
    result = subprocess.run(
        [sys.executable, "-Bu", f"board/hello/{script}", str(elf), "--profile", PROFILE, *args],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace",
        check=False,
    )
    print(f"=== {name} (exit {result.returncode}) ===\n{result.stdout}", flush=True)
    return result.returncode == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    args = parser.parse_args()
    if not args.elf.is_file():
        parser.error(f"Missing linked hardware ELF: {args.elf}")
    workers = min(4, os.cpu_count() or 1)
    with ThreadPoolExecutor(max_workers=workers) as pool:
        results = list(pool.map(lambda scenario: replay(args.elf, scenario), REPLAYS))
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
