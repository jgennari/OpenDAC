"""Assemble the public site from the exact web and player artifacts tested in CI."""
from hashlib import sha256
import json
from pathlib import Path
import re
import shutil
import sys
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
    archive = dist / f"OpenDAC-player-{version}.zip"
    checksum = archive.with_suffix(".zip.sha256").read_text().split()
    if checksum != [sha256(archive.read_bytes()).hexdigest(), archive.name]:
        raise ValueError("Player archive checksum mismatch")
    with ZipFile(archive) as bundle:
        rx = bundle.read("player.bin")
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
    stage(sys.argv[1], sys.argv[2], ROOT / "target/web", ROOT / "target/dist",
          ROOT / "target/opendac-release")
