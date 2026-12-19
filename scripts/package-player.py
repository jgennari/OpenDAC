#!/usr/bin/env python3
"""Package the verified OpenDAC player build for Virtual Nano."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from elftools.common.exceptions import ELFError


ROOT = Path(__file__).resolve().parents[1]
ELF = ROOT / "target/live-player-verify/thumbv7m-none-eabi/release/menu"
DIST = ROOT / "target/dist"
sys.path.insert(0, str(ROOT / "board/image"))
import nano


README = """OpenDAC Player for Virtual Nano

Extract player.bin and load it in Virtual Nano. In the desktop simulator, drag
player.bin onto the window or launch the simulator with --firmware player.bin.
In the browser simulator, open Nano firmware & virtual SD, choose Import
firmware, select player.bin, and click Run firmware.

Use these raw Cortex-M3 executable bytes only in Virtual Nano. Keep player.bin
off physical devices. Flashing can leave a device unusable.

latest.json records the release tag, source commit, SHA-256 digest and byte
length of player.bin. The separate .zip.sha256 checks the whole ZIP archive.
See THIRD_PARTY_NOTICES.md and pvmp3/ for third-party license notices.
"""


def package(version):
    rx = nano.elf_rx(nano.read(ELF, 32 << 20), nano.PLAYER_PROFILE)
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    metadata = {"version": version, "commit": commit, "sha256": sha256(rx).hexdigest(), "size": len(rx)}
    archive = f"OpenDAC-player-{version}.zip"
    checksum = archive + ".sha256"

    DIST.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".player-", dir=DIST) as temporary:
        staging = Path(temporary)
        # Fixed ZIP header timestamps keep repeated packaging of the same inputs stable.
        with ZipFile(staging / archive, "w") as bundle:
            for name, data in (
                ("player.bin", rx),
                ("latest.json", json.dumps(metadata, indent=2) + "\n"),
                ("README.txt", README),
                ("THIRD_PARTY_NOTICES.md", (ROOT / "THIRD_PARTY_NOTICES.md").read_bytes()),
                ("pvmp3/LICENSE", (ROOT / "board/vendor/pvmp3/LICENSE").read_bytes()),
                ("pvmp3/NOTICE", (ROOT / "board/vendor/pvmp3/NOTICE").read_bytes()),
            ):
                bundle.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
        digest = sha256((staging / archive).read_bytes()).hexdigest()
        (staging / checksum).write_bytes(f"{digest}  {archive}\n".encode("ascii"))
        for name in (archive, checksum):
            (staging / name).replace(DIST / name)
    print(f"{DIST / archive} RX bytes={len(rx)} sha256={metadata['sha256']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Release tag vMAJOR.MINOR.PATCH")
    args = parser.parse_args()
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", args.version):
        parser.error("expected vMAJOR.MINOR.PATCH")
    try:
        package(args.version)
    except (OSError, ValueError, ELFError, struct.error, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Player packaging failed: {error}") from None
