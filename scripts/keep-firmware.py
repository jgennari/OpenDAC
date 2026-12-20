"""Retain each distinct linked menu payload for the local emulator picker."""

from hashlib import sha256
import os
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "board"))
from image.nano import elf_rx


def keep(profile, elf):
    rx = elf_rx(elf.read_bytes(), profile)
    digest = sha256(rx).hexdigest()
    folder = Path(os.environ.get("ECHOLAB_FIRMWARE_DIR", ROOT / "target/firmware")).resolve()
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / f"{profile}-{digest[:16]}.bin"
    try:
        with path.open("xb") as output:
            output.write(rx)
    except FileExistsError:
        if path.read_bytes() != rx:
            raise SystemExit(f"Different firmware already exists at {path}")
    print(f"Virtual Nano: {path.relative_to(ROOT) if path.is_relative_to(ROOT) else path}")


if __name__ == "__main__":
    keep(sys.argv[1], Path(sys.argv[2]))
