#!/usr/bin/env python3
"""Package the emulated USB-disabled rocker firmware from source, offline."""

import argparse
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import os
import re
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile

from elftools.elf.elffile import ELFFile

from live_identity import LIVE_IDENTITIES


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "board/image"))
import nano


WARNING = """EXPERIMENTAL OpenDAC firmware for the FiiO Echo Nano

This archive contains the USB-disabled legacy rocker menu's raw Cortex-M3 RX
segment at 0x03050000. It is a silent OLED and controls demonstration. It has
no USB recovery command or Live Device support.

Keep this binary off the device. It is not a retail update or a complete flash
image. A failed boot can leave the player unusable, and recovery from an
arbitrary failure is unverified. Only emulated paths were verified in the
release build. No automatic flashing is provided.
"""


def package(version, dist):
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    changes = subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True)
    source = f"{commit} (local changes present)" if changes else commit
    dist.mkdir(parents=True, exist_ok=True)
    stem = f"EchoLab-firmware-EXPERIMENTAL-rocker-usb-disabled-{version}"
    with tempfile.TemporaryDirectory(prefix=".firmware-", dir=dist) as temp:
        staging = Path(temp)
        build = staging / "build"
        # The first flag selects the build, the second enables ADC checks in verify.py.
        subprocess.run(
            ["sh", ROOT / "board/menu/check.sh", "--rocker", "--rocker"],
            cwd=ROOT,
            env={**os.environ, "PYTHON": sys.executable, "CARGO_TARGET_DIR": str(build)},
            check=True,
        )
        elf = build / "rocker/thumbv7m-none-eabi/release/menu"
        raw = nano.read(elf, 32 << 20)
        rx = nano.elf_rx(raw, "rocker")
        # Exercise the existing slot gate in memory. Ship only the ELF's RX bytes.
        nano.verify(nano.pack(rx, "rocker"), raw, "rocker")
        nano.require(all(product.encode("utf-16le") not in rx for _, product in LIVE_IDENTITIES)
                     and bytes.fromhex("09120100") not in rx,
                     "unexpected Live Device USB descriptor or VID/PID")
        symbols = ELFFile(BytesIO(raw)).get_section_by_name(".symtab")
        markers = ("menu3usb", "poll_usb", "return_to_loader")
        nano.require(symbols is not None and not any(
            marker in symbol.name for symbol in symbols.iter_symbols() for marker in markers
        ), "missing ELF symbols or unexpected USB code")

        rx_digest = sha256(rx).hexdigest()
        metadata = (
            f"Version {version}\nSource commit {source}\n"
            f"Features legacy-menu,rocker (default features disabled)\n"
            f"RX address {nano.BASE:#010x}\nRX length {len(rx)} bytes\n"
            f"RX SHA-256 {rx_digest}\n"
        )
        archive = stem + ".zip"
        with ZipFile(staging / archive, "w", ZIP_DEFLATED) as bundle:
            bundle.writestr(stem + ".bin", rx)
            bundle.writestr("README.txt", WARNING + "\n" + metadata)
            for name in ("LICENSE", "THIRD_PARTY_NOTICES.md"):
                if (ROOT / name).is_file():
                    bundle.write(ROOT / name, name)
        checksum = archive + ".sha256"
        digest = sha256((staging / archive).read_bytes()).hexdigest()
        (staging / checksum).write_bytes(f"{digest}  {archive}\n".encode("ascii"))
        for name in (archive, checksum):
            (staging / name).replace(dist / name)
    print(f"{dist / archive} RX bytes={len(rx)} sha256={rx_digest}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Release tag vMAJOR.MINOR.PATCH")
    parser.add_argument("--dist", type=Path, default=ROOT / "target/dist")
    args = parser.parse_args()
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", args.version):
        parser.error("expected vMAJOR.MINOR.PATCH")
    package(args.version, args.dist.resolve())
