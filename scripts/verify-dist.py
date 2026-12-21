"""Run the independent offline checks for a staged local distribution."""

import argparse
from collections import deque
from dataclasses import dataclass
import os
from pathlib import Path
import signal
import subprocess
import sys
from time import monotonic, sleep

ROOT = Path(__file__).resolve().parents[1]
MAX_CHECKS = min(4, os.cpu_count() or 1)


@dataclass(frozen=True)
class Check:
    name: str
    command: tuple
    after: str = ""
    cargo_target: Path | None = None

    def start(self):
        env = dict(os.environ)
        if self.cargo_target is not None:
            env["CARGO_TARGET_DIR"] = str(self.cargo_target)
        group = ({"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if os.name == "nt"
                 else {"start_new_session": True})
        return subprocess.Popen(self.command, cwd=ROOT, env=env, **group)


def plan(staging, version):
    elf = staging / "firmware/opendac-native.elf"
    candidate = elf.with_suffix(".candidate")
    web = staging / "web"
    target = ROOT / "target"
    player = target / "live-player-verify"

    def hardware(name, script, *options):
        return Check(name, (sys.executable, "-Bu", script, elf, "--profile", "menu192-native", *options))

    irq = "board/hello/live_engine_irq_verify.py"
    yield hardware("hardware-irq-restart", irq, "--codec-irq", "--restart")
    yield Check("virtual-nano", (sys.executable, "-Bu", "scripts/virtual_player.py",
                               player / "thumbv7m-none-eabi/release/menu", "--host-tests"),
                cargo_target=player)
    yield hardware("hardware-irq-unmute", irq, "--codec-irq", "--fault", "unmute")
    yield hardware("hardware-irq-stuck", irq, "--codec-irq", "--fault", "stuck")
    yield hardware("hardware-output", "board/hello/live_output_profile_verify.py")
    yield hardware("hardware-memory", "scripts/verify-player-memory.py")
    if candidate.is_file():
        yield Check("hardware-candidate", (sys.executable, "-B", "board/image/nano.py", "verify",
                                         candidate, elf, "--profile", "menu192-native"))
    yield Check("web-browser", ("sh", "./scripts/web-smoke.sh", web))
    yield Check("web-firmware", ("sh", "./scripts/nano-smoke.sh", web, "--release", version),
                after="web-browser")
    yield Check("simulator-clippy", ("cargo", "clippy", "--locked", "-p", "echolab-sim",
                                    "--all-targets", "--", "-D", "warnings"), cargo_target=target)
    yield Check("simulator-tests", ("cargo", "test", "--locked", "--release", "-p", "echolab-sim"),
                after="simulator-clippy", cargo_target=target)


def stop_checks(processes):
    if not processes:
        return
    if os.name == "nt":
        for process in processes:
            subprocess.run(("taskkill", "/PID", str(process.pid), "/T", "/F"),
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
            if process.poll() is None:
                process.kill()
    else:
        # A check can spawn browsers, converters, or Cargo workers.
        for sig in (signal.SIGTERM, signal.SIGKILL):
            for process in processes:
                process.poll()
                try:
                    os.killpg(process.pid, sig)
                except ProcessLookupError:
                    pass
                except PermissionError:
                    # Darwin can report EPERM for a group with only zombies.
                    process.send_signal(sig)
            if sig == signal.SIGTERM:
                sleep(0.2)
    for process in processes:
        process.wait()


def run_checks(checks, records, limit=MAX_CHECKS):
    pending = deque(checks)
    passed = set()
    running = {}
    try:
        while pending or running:
            for check, (process, started) in list(running.items()):
                status = process.poll()
                if status is None:
                    continue
                result = "passed" if status == 0 else "failed"
                print(f"{check.name}\t{result}\t{monotonic() - started:.3f}", file=records, flush=True)
                if status:
                    raise subprocess.CalledProcessError(status, check.name)
                del running[check]
                passed.add(check.name)
                print(f"==> verify: {check.name} passed", flush=True)
            for _ in range(len(pending)):
                if len(running) >= limit:
                    break
                check = pending.popleft()
                if check.after and check.after not in passed:
                    pending.append(check)
                    continue
                print(f"==> verify: {check.name}", flush=True)
                running[check] = (check.start(), monotonic())
            if running:
                sleep(0.1)
            elif pending:
                raise ValueError("unresolved verification dependencies")
    finally:
        stop_checks([process for process, _ in running.values()])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("staging", type=Path)
    parser.add_argument("records", type=Path)
    parser.add_argument("version")
    args = parser.parse_args()

    def interrupted(signum, _frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, interrupted)
    signal.signal(signal.SIGINT, interrupted)
    try:
        with args.records.open("a") as records:
            run_checks(plan(args.staging, args.version), records)
    except subprocess.CalledProcessError as error:
        status = error.returncode
        parser.exit(128 - status if status < 0 else status,
                    f"build-dist: verification failed: {error.cmd} (status {status})\n")
    except (OSError, ValueError) as error:
        parser.exit(1, f"build-dist: verification failed: {error}\n")


if __name__ == "__main__":
    main()
