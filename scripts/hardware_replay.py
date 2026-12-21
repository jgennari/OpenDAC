#!/usr/bin/env python3
"""Identify reusable standard hardware replays in the local verified bundle."""

import argparse
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path
import platform
import shutil
import stat
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
ELF_PATH = "firmware/opendac-native.elf"
RECEIPT_PATH = "firmware/opendac-native.replay.json"
PROFILE = "menu192-native"
SHARED_IRQ_SCENARIOS = (("--restart",), ("--fault", "unmute"), ("--fault", "stuck"))
CHECK_NAMES = ("hardware-output", "hardware-irq-restart",
               "hardware-irq-unmute", "hardware-irq-stuck")
REPLAY_SOURCES = (
    "scripts/build-dist.sh", "scripts/deploy.py", "scripts/hardware_replay.py",
    "scripts/verify-dist.py",
    "scripts/cal_probe.py", "scripts/cal_handoff.py", "scripts/phase5_verify.py",
    "scripts/live_identity.py", "board/hello/fixtures/pulse.flac",
)


def digest(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def probe(*args):
    return subprocess.check_output(args, cwd=ROOT, timeout=15, text=True).strip()


def tool_identity(command, version_flag):
    executable = shutil.which(command)
    if executable is None:
        raise ValueError(f"Missing replay tool {command}")
    return {"version": probe(executable, version_flag), "sha256": digest(Path(executable))}


def python_package_identity(package):
    directory = Path(package.__file__).parent
    return {
        "version": package.__version__,
        "modules": {path.relative_to(directory).as_posix(): digest(path)
                    for path in sorted(directory.rglob("*.py"))},
    }


def identity(elf):
    # Capture the loaded Python bindings and the native Unicorn API version
    # from the same interpreter used for the replays.
    import elftools
    import unicorn
    from unicorn.unicorn_py3.unicorn import uclib

    # Include the replay modules as a group so changes to their imports cannot
    # silently drop a transitive dependency from the fingerprint.
    inputs = [ROOT / path for path in REPLAY_SOURCES]
    for directory in ("board/hello", "board/image"):
        inputs.extend((ROOT / directory).glob("*.py"))
    sysroot = Path(probe("rustc", "--print", "sysroot"))
    objdump, = sysroot.glob("lib/rustlib/*/bin/llvm-objdump")
    return {
        "schema": 1,
        "profile": PROFILE,
        "elf_sha256": digest(elf),
        "checks": list(CHECK_NAMES),
        "scenarios": [list(args) for args in SHARED_IRQ_SCENARIOS],
        "inputs": {path.relative_to(ROOT).as_posix(): digest(path) for path in sorted(inputs)},
        "host": [platform.system(), platform.machine()],
        "python": {"version": sys.version, "sha256": digest(Path(sys.executable))},
        "pyelftools": python_package_identity(elftools),
        "unicorn": {**python_package_identity(unicorn), "api": list(unicorn.uc_version()),
                    "library_sha256": digest(Path(uclib._name))},
        "flac": tool_identity("flac", "--version"),
        "ffmpeg": tool_identity("ffmpeg", "-version"),
        "objdump": tool_identity(objdump, "--version"),
    }


def publish(elf, snapshot, receipt):
    captured = json.loads(snapshot.read_bytes())
    if captured != identity(elf):
        raise ValueError("Hardware replay inputs changed during verification")
    with receipt.open("x", encoding="utf-8") as output:
        json.dump(captured, output, sort_keys=True, indent=2)
        output.write("\n")


def trusted_path(path, *, directory=False):
    info = path.lstat()
    expected_type = stat.S_ISDIR if directory else stat.S_ISREG
    if not expected_type(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o022:
        raise ValueError(f"Untrusted local build path {path}")


def read_record(path):
    trusted_path(path)
    with path.open("rb") as source:
        data = source.read(1024 * 1024 + 1)
    if len(data) > 1024 * 1024:
        raise ValueError(f"Oversized local build record {path}")
    return data


def verify_local_replay(elf):
    target = ROOT / "target"
    bundle = target / "dist"
    for path in (target, bundle, bundle / "firmware"):
        trusted_path(path, directory=True)

    manifest = json.loads(read_record(bundle / "manifest.json"))
    verification = manifest["verification"]
    if manifest["schema"] != 1 or verification["status"] != "passed":
        raise ValueError("Local distribution lacks successful verification")
    for name in CHECK_NAMES:
        states = [check["status"] for check in verification["checks"] if check["name"] == name]
        if states != ["passed"]:
            raise ValueError(f"Local distribution lacks successful {name}")

    receipt_data = read_record(bundle / RECEIPT_PATH)
    published_elf = bundle / ELF_PATH
    trusted_path(published_elf)
    published_digest = digest(published_elf)
    for path, checksum in ((RECEIPT_PATH, sha256(receipt_data).hexdigest()),
                           (ELF_PATH, published_digest)):
        hashes = [entry["sha256"] for entry in manifest["artifacts"] if entry["path"] == path]
        if hashes != [checksum]:
            raise ValueError(f"Local artifact differs from manifest: {path}")
    receipt = json.loads(receipt_data)
    if receipt != identity(elf) or receipt["elf_sha256"] != published_digest:
        raise ValueError("Local hardware replay identity differs from the pinned install")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    for action in ("capture", "publish", "check"):
        command = commands.add_parser(action)
        command.add_argument("--elf", type=Path, required=True)
        if action in ("capture", "publish"):
            command.add_argument("--identity", type=Path, required=True)
        if action == "publish":
            command.add_argument("--receipt", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.action == "capture":
            args.identity.write_text(json.dumps(identity(args.elf)), encoding="utf-8")
        elif args.action == "publish":
            publish(args.elf, args.identity, args.receipt)
        else:
            verify_local_replay(args.elf)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, ImportError,
            subprocess.SubprocessError) as error:
        parser.exit(1, f"Hardware replay {args.action}: {error}\n")


if __name__ == "__main__":
    main()
