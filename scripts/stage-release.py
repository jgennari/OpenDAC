"""Assemble the public site from the exact web and player artifacts tested in CI."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import shutil
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
ASSETS = (
    "index.html", "style.css", "app.js", "THIRD_PARTY_NOTICES.txt",
    "LIBERATION-FONTS-LICENSE.txt", "pkg/echolab_sim.js", "pkg/echolab_sim_bg.wasm",
)
MARKER = "<!-- RELEASE_FIRMWARE -->"


def stage(version, commit, web, dist, public):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", version) or not re.fullmatch("[a-f0-9]{40}", commit):
        raise ValueError("Expected a version tag and full commit SHA")
    stem = f"opendac-player-{version}"
    archive = dist / (stem + ".zip")
    member_names = {stem + ".bin"}
    # The legacy and current names differ only by case on disk.
    if archive.name not in {entry.name for entry in dist.iterdir()}:
        archive = dist / f"OpenDAC-player-{version}.zip"
        member_names = {"opendac-player.bin", "player.bin"}
    checksum = archive.with_suffix(".zip.sha256").read_text().split()
    if checksum != [sha256(archive.read_bytes()).hexdigest(), archive.name]:
        raise ValueError("Player archive checksum mismatch")
    with ZipFile(archive) as bundle:
        members = [entry for entry in bundle.infolist() if entry.filename in member_names]
        if len(members) != 1 or members[0].file_size != 152 * 1024:
            raise ValueError("Expected one 152 KiB Virtual Nano player in the archive")
        rx = bundle.read(members[0])
        manifest = bundle.read("latest.json")
        notices = bundle.read("THIRD_PARTY_NOTICES.md")
    if len(rx) != 152 * 1024 or json.loads(manifest) != {
        "version": version, "commit": commit, "size": len(rx), "sha256": sha256(rx).hexdigest()
    }:
        raise ValueError("Player bytes, tag or commit do not match the release manifest")
    if notices != (web / "THIRD_PARTY_NOTICES.txt").read_bytes():
        raise ValueError("Web and player notices differ")
    html = (web / "index.html").read_text()
    if html.count(MARKER) != 1:
        raise ValueError("Missing or ambiguous firmware marker")
    public.mkdir(parents=True, exist_ok=False)
    for name in ASSETS:
        out = public / name
        out.parent.mkdir(exist_ok=True)
        if name == "index.html":
            out.write_text(html.replace(MARKER, f'<meta name="opendac-firmware" content="{version}">'))
        else:
            shutil.copyfile(web / name, out)
    shutil.copyfile(ROOT / "sim/web/_headers", public / "_headers")
    firmware = public / "firmware"
    firmware.mkdir()
    (firmware / "latest.json").write_bytes(manifest)
    (firmware / "player.bin").write_bytes(rx)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Release tag vMAJOR.MINOR.PATCH")
    parser.add_argument("commit", help="Full source commit SHA")
    parser.add_argument("--web", type=Path, default=ROOT / "target/web")
    parser.add_argument("--dist", type=Path, default=ROOT / "target/dist")
    parser.add_argument("--public", type=Path, default=ROOT / "target/opendac-release")
    args = parser.parse_args()
    stage(args.version, args.commit, args.web, args.dist, args.public)
