"""Verify and publish the hardware player ELF and its slot image."""

from hashlib import sha256
from pathlib import Path
import argparse
import fcntl
import os
import struct
import sys
import tempfile

from live_identity import has_live_descriptors

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "board/image"))
import nano
from elftools.common.exceptions import ELFError

HARDWARE_PROFILE = "menu192-native"
ARTIFACT_NAME = "opendac-native"


def package(elf, output_dir=nano.TARGET / "deploy"):
    profile = HARDWARE_PROFILE
    backup = Path(nano.read(nano.TARGET / "usb/backup-path", 4096).decode().strip())
    nano.require(backup.is_absolute(), "expected absolute backup directory")
    print(nano.reference(nano.read(backup / "slot-0.bin", nano.SLOT)))

    raw = nano.read(elf, 32 << 20)
    slot = nano.pack(nano.elf_rx(raw, profile), profile)
    rx = nano.verify(slot, raw, profile)
    nano.require(has_live_descriptors(rx), "missing Live USB identity")

    deploy = output_dir.absolute()
    deploy.mkdir(parents=True, exist_ok=True)
    files = ((ARTIFACT_NAME + ".elf", raw), (ARTIFACT_NAME + ".candidate", slot))
    with tempfile.TemporaryDirectory(prefix=".live-package-", dir=deploy) as directory:
        staged = Path(directory)
        for name, data in files:
            (staged / name).write_bytes(data)
        # Serialize publication by concurrent packaging runs.
        fd = os.open(deploy, os.O_RDONLY | os.O_DIRECTORY)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX)
            for name, _ in files:
                (staged / name).replace(deploy / name)
            for name, data in files:
                path = deploy / name
                digest = sha256(path.read_bytes()).hexdigest()
                nano.require(digest == sha256(data).hexdigest(), f"{path}: SHA-256 mismatch")
                display = path.relative_to(ROOT) if path.is_relative_to(ROOT) else path
                print(f"{display} bytes={len(data)} sha256={digest}")
        finally:
            os.close(fd)


if __name__ == "__main__":
    try:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("elf", type=Path)
        parser.add_argument("--profile", choices=(HARDWARE_PROFILE,), default=HARDWARE_PROFILE)
        parser.add_argument("--output-dir", type=Path, default=nano.TARGET / "deploy")
        args = parser.parse_args()
        package(args.elf, args.output_dir)
    except (OSError, ValueError, ELFError, struct.error) as error:
        raise SystemExit(f"Live packaging failed: {error}") from None
