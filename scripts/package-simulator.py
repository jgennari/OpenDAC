#!/usr/bin/env python3
"""Build, smoke-test, and archive the native simulator for the current host."""

import argparse
from hashlib import file_digest
from pathlib import Path
import os
import platform
import plistlib
import re
import shutil
import subprocess
import tarfile
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]


def run(*args, **kwargs):
    subprocess.run(args, cwd=ROOT, check=True, **kwargs)


def package(version, dist):
    system = platform.system()
    machine = platform.machine().lower()
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(machine, machine)
    if system not in {"Darwin", "Linux", "Windows"} or arch not in {"arm64", "x86_64"}:
        raise SystemExit(f"Unsupported packaging host: {system} {machine}")

    target = (ROOT / os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
    env = {**os.environ, "CARGO_TARGET_DIR": str(target)}
    os_name = {"Darwin": "macOS", "Linux": "Linux", "Windows": "Windows"}[system]
    stem = f"EchoLab-{os_name}-{arch}-{version}"
    archive = stem + (".tar.gz" if system == "Linux" else ".zip")
    dist.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix=".simulator-", dir=dist) as temp:
        stage = Path(temp) / stem
        stage.mkdir()
        shutil.copyfile(ROOT / "sim/web/fonts/LICENSE", stage / "LIBERATION-FONTS-LICENSE.txt")
        for name in ("LICENSE", "THIRD_PARTY_NOTICES.md"):
            source = ROOT / name
            if source.is_file():
                shutil.copyfile(source, stage / name)

        if system == "Darwin":
            run("sh", ROOT / "scripts/mac-app.sh", env=env)
            app = target / "release/EchoLab.app"
            actual = subprocess.check_output(
                ["lipo", "-archs", app / "Contents/MacOS/echolab-sim"], text=True
            ).strip()
            if actual != arch:
                raise SystemExit(f"Unexpected simulator architecture: {actual}")
            bundled_app = stage / app.name
            run("ditto", app, bundled_app)
            info = bundled_app / "Contents/Info.plist"
            metadata = plistlib.loads(info.read_bytes())
            metadata["CFBundleShortVersionString"] = version[1:]
            metadata["CFBundleVersion"] = version[1:]
            info.write_bytes(plistlib.dumps(metadata))
            run("plutil", "-lint", info)
            run("codesign", "--force", "--sign", "-", bundled_app)
            run("ditto", "-c", "-k", "--keepParent", stage, Path(temp) / archive)
            extracted = Path(temp) / "extracted"
            run("ditto", "-x", "-k", Path(temp) / archive, extracted)
            run("codesign", "--verify", "--strict", extracted / stem / app.name)
        else:
            run("cargo", "build", "--locked", "--release", "-p", "echolab-sim", env=env)
            executable = "echolab-sim.exe" if system == "Windows" else "echolab-sim"
            binary = Path(shutil.copy2(target / "release" / executable, stage))
            preview = Path(temp) / "oled.png"
            run(binary, "--oled", preview, "select", "next", "back")
            if preview.read_bytes()[:8] != b"\x89PNG\r\n\x1a\n":
                raise SystemExit("Simulator smoke test did not produce a PNG")
            if system == "Linux":
                with tarfile.open(Path(temp) / archive, "w:gz") as bundle:
                    bundle.add(stage, arcname=stem)
            else:
                with ZipFile(Path(temp) / archive, "w", ZIP_DEFLATED) as bundle:
                    for member in sorted(stage.iterdir()):
                        bundle.write(member, f"{stem}/{member.name}")

        with (Path(temp) / archive).open("rb") as stream:
            digest = file_digest(stream, "sha256").hexdigest()
        checksum = archive + ".sha256"
        (Path(temp) / checksum).write_bytes(f"{digest}  {archive}\n".encode("ascii"))
        for name in (archive, checksum):
            (Path(temp) / name).replace(dist / name)
    print(dist / archive)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Release tag vMAJOR.MINOR.PATCH")
    parser.add_argument("--dist", type=Path, default=ROOT / "target/dist")
    args = parser.parse_args()
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", args.version):
        parser.error("expected vMAJOR.MINOR.PATCH")
    package(args.version, args.dist.resolve())
