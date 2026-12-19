#!/usr/bin/env python3
"""Regenerate or check OpenDAC's locked Cargo and bundled third-party notices."""

import argparse
from collections import defaultdict
from functools import lru_cache
import json
from pathlib import Path
import re
import subprocess
import sys
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "THIRD_PARTY_NOTICES.md"
TARGETS = {
    "macOS": "aarch64-apple-darwin",
    "Windows": "x86_64-pc-windows-msvc",
    "Linux": "x86_64-unknown-linux-gnu",
    "Web": "wasm32-unknown-unknown",
}
NOTICE_NAME = re.compile(r"^(licen[cs]es?|notices?|copying|copyright|unlicense)([._-]|$)", re.I)
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"

# Upstream repositories for archives that omit their license documents.
OBJC_LICENSE_FILES = {
    "4fc083f1c6d6784577e38b0ee8dbd344481e2fd2": "LICENSE.txt",
    "5237cbf081d04ef75a1f6a207b4018e7c1ae7438": "LICENSE.txt",
    "e282618be4c3a3b9542957e0c8540e9588472ce8": "LICENSE.txt",
    "b4167b582b2f75f9a1be75495c41b765344fd03c": "LICENSE.md",
    "d7d2fa23ceaa5e6096c923b081040e5d81b3b9df": "LICENSE.md",
    "7b1abfd750a2cacaea71d6a56ecfb83cb7de560b": "LICENSE.md",
    "8d214f5477365ffcbcbb7de058c86ed9a518efb7": "LICENSE.md",
}
DISPATCH_RELEASE = ("dispatch", "0.2.0", "82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748")
HIDAPI_LICENSES = (
    "etc/hidapi/LICENSE.txt",
    "etc/hidapi/LICENSE-bsd.txt",
    "etc/hidapi/LICENSE-orig.txt",
    "etc/hidapi/LICENSE-gpl3.txt",
)


def dependencies(target):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
        cwd=ROOT,
    ))
    # Workspace metadata also resolves features enabled by tests and other
    # workspace members. Use the simulator's build graph to select metadata rows.
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "--package", "echolab-sim", "--target", target,
         "--edges", "normal,build", "--prefix", "none", "--format", "{p}", "--color", "never"],
        cwd=ROOT, text=True,
    )
    packages = defaultdict(list)
    for package in metadata["packages"]:
        packages[package["name"], package["version"]].append(package)
    selected = set()
    for line in tree.splitlines():
        name, version, *_ = line.split(maxsplit=2)
        selected.add((name, version.removeprefix("v")))

    workspace = set(metadata["workspace_members"])
    for key in sorted(selected):
        matches = packages[key]
        if len(matches) != 1:
            raise ValueError(f"Expected one Cargo metadata package for {key} on {target}")
        package = matches[0]
        if package["id"] in workspace:
            continue
        if package["source"] != CRATES_IO:
            raise ValueError(f"Review the source for third-party package {package['id']}")
        yield package


def normalize(raw):
    # Keep the text and indentation while normalizing newlines and trailing whitespace.
    return "\n".join(line.rstrip() for line in raw.splitlines()).strip("\n")


@lru_cache(maxsize=None)
def upstream_notice(repo, commit, filename):
    url = f"https://raw.githubusercontent.com/{repo}/{commit}/{filename}"
    with urlopen(url, timeout=15) as response:
        return f"[Upstream {filename}]({url})", normalize(response.read().decode("utf-8"))


def package_notices(package):
    name, version = package["name"], package["version"]
    root = Path(package["manifest_path"]).parent
    paths = {path for path in root.iterdir() if path.is_file() and NOTICE_NAME.match(path.name)}
    for path in root.iterdir():
        if path.is_dir() and path.name.lower() in {"license", "licenses"}:
            paths.update(file for file in path.rglob("*") if file.is_file())
    if package["license_file"]:
        paths.add(root / package["license_file"])
    if name == "hidapi":
        paths.update(root / path for path in HIDAPI_LICENSES)
    if name == "tracing-core":
        paths.add(root / "src/spin/LICENSE")

    notices = [
        (f"`{path.relative_to(root).as_posix()}`", normalize(path.read_text(encoding="utf-8")))
        for path in sorted(paths)
    ]
    if (name, version) == ("symphonia-codec-pcm", "0.6.1"):
        source = (root / "src/lib.rs").read_text(encoding="utf-8")
        start = source.index("// alaw_to_linear and mulaw_to_linear are adaptations")
        end = source.index("const XLAW_QUANT_MASK:", start)
        sun_notice = "\n".join(line.removeprefix("//").removeprefix(" ")
                               for line in source[start:end].splitlines())
        notices.append(("`src/lib.rs` (Sun Microsystems G.711 notice)", normalize(sun_notice)))
    if notices:
        return notices

    vcs = root / ".cargo_vcs_info.json"
    commit = json.loads(vcs.read_text(encoding="utf-8"))["git"]["sha1"] if vcs.is_file() else None
    if package["repository"] == "https://github.com/madsmtm/objc2" and commit in OBJC_LICENSE_FILES:
        notices.append(upstream_notice("madsmtm/objc2", commit, OBJC_LICENSE_FILES[commit]))
        if OBJC_LICENSE_FILES[commit] == "LICENSE.md":
            # The newer overview links to the license terms. Include the
            # project's earlier full MIT text and retain the overview above.
            notices.append(upstream_notice(
                "madsmtm/objc2", "e282618be4c3a3b9542957e0c8540e9588472ce8", "LICENSE.txt",
            ))
        return notices
    if (name, version, commit) == (
        "dasp_sample", "0.11.0", "97c3bb9b2363c0b46ac1633858bf1054fd02a980",
    ):
        return [
            upstream_notice("rustaudio/sample", commit, filename)
            for filename in ("LICENSE-APACHE", "LICENSE-MIT")
        ]
    if (name, version, commit) == DISPATCH_RELEASE and package["license"] == "MIT":
        _, template = upstream_notice(
            "spdx/license-list-data", "8a04f0303d95c4f932210b118588c662665bd383", "text/MIT.txt",
        )
        permission = template.split("\n\n", maxsplit=2)[2]
        label = "[SPDX MIT template](https://spdx.org/licenses/MIT.html)"
        return [(label, permission)]
    raise ValueError(f"No license or notice text found for {name} {version}")


def source_archive(name, version):
    return f"https://static.crates.io/crates/{name}/{name}-{version}.crate"


def render():
    packages = {}
    platforms = defaultdict(list)
    for platform, target in TARGETS.items():
        for package in dependencies(target):
            key = package["name"], package["version"]
            packages[key] = package
            platforms[key].append(platform)

    text = {}

    def reference(notice):
        if not notice:
            raise ValueError("Encountered an empty notice")
        number = text.setdefault(notice, len(text) + 1)
        return f"[{number}](#notice-{number})"

    font_path = "sim/web/fonts/LICENSE"
    font = reference(normalize((ROOT / font_path).read_text(encoding="utf-8")))
    rows = []
    mpl_sources = []
    for (name, version), package in sorted(packages.items()):
        license_id = package["license"]
        if not license_id and not package["license_file"]:
            raise ValueError(f"No declared license for {name} {version}")
        refs = ", ".join(
            f"{label} {reference(notice)}" for label, notice in package_notices(package)
        )
        source = source_archive(name, version)
        rows.append(
            f"| [{name} {version}]({source}) | `{license_id or 'See license file'}` | "
            f"{', '.join(platforms[name, version])} | {refs} |"
        )
        if license_id and "MPL-2.0" in license_id:
            mpl_sources.append(f"- [{name} {version}]({source})")

    mp3_dir = "board/vendor/pvmp3"
    mp3_license = reference(normalize((ROOT / mp3_dir / "LICENSE").read_text(encoding="utf-8")))
    mp3_notice = reference(normalize((ROOT / mp3_dir / "NOTICE").read_text(encoding="utf-8")))

    lines = [
        "# OpenDAC third-party notices",
        "",
        "Generated by `python3 scripts/third_party_notices.py` using locked Cargo",
        "metadata and the simulator's target-specific Cargo dependency tree.",
        "Regeneration may fetch crates and license files from pinned upstream revisions.",
        "The inventory follows the simulator's normal and build dependencies, including",
        "procedural macros, on the release targets below. System libraries and the",
        "Rust toolchain are outside the Cargo inventory.",
        "",
        *[f"- {platform} (`{target}`)" for platform, target in TARGETS.items()],
        "",
        "## Bundled font",
        "",
        f"Liberation Sans Bold (`LiberationSans-Bold.ttf`) is embedded in the simulator.",
        f"Its SIL Open Font License 1.1 and copyright notice are reproduced in {font}",
        f"from `{font_path}`.",
        "",
        "## Release notes",
        "",
        "- `dispatch 0.2.0` declares MIT and lists Steven Sheldon as its author.",
        "  The published archive and recorded upstream revision have no separate",
        "  copyright or license notice. The permission text in the table is",
        "  supplied from the SPDX MIT template.",
        f"  [Recorded upstream revision `{DISPATCH_RELEASE[2]}`](https://github.com/SSheldon/rust-dispatch/tree/{DISPATCH_RELEASE[2]})",
        "- The objc2 project flags uncertainty about redistribution of bindings",
        "  derived from Apple SDKs.",
        "  [Upstream license overview](https://github.com/madsmtm/objc2/blob/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md)",
        "- The desktop builds compile bundled HIDAPI C sources. The HIDAPI",
        "  license notice below identifies its three licensing options, including",
        "  the BSD-style option. The Rust wrapper separately declares MIT.",
        "",
        "## MPL 2.0 source code",
        "",
        "Download the exact corresponding source for the MPL-covered code in the",
        "OpenDAC simulator's desktop and web builds using the direct crates.io",
        "archive links below. Each archive contains the Cargo.lock version used",
        "in the build and its Mozilla Public License 2.0 (`LICENSE`). The full",
        "license text is also reproduced in the notices below.",
        "",
        *mpl_sources,
        "",
        "## Cargo dependency inventory",
        "",
        "| Package archive | Declared license | Targets | License and notice texts |",
        "| --- | --- | --- | --- |",
        *rows,
        "",
        "## Nano firmware MP3 decoder",
        "",
        "The `live-player` firmware includes OpenDAC's adaptation of the PacketVideo",
        "OpenCore MP3 decoder, vendored from microMP3. The Apache License 2.0",
        f"is reproduced in {mp3_license} from `{mp3_dir}/LICENSE`. The upstream",
        f"attribution and OpenDAC modification notice are reproduced in {mp3_notice}",
        f"from `{mp3_dir}/NOTICE`.",
        "",
        "## License and notice texts",
    ]
    for notice, number in text.items():
        fence = "~" * max(3, 1 + max(map(len, re.findall(r"~+", notice)), default=0))
        lines.extend(["", f"### Notice {number}", "", fence + "text", notice, fence])
    return ("\n".join(lines) + "\n").encode("utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the checked-in notices differ")
    args = parser.parse_args()
    try:
        generated = render()
        if args.check:
            if not OUTPUT.is_file() or OUTPUT.read_bytes() != generated:
                parser.exit(1, "THIRD_PARTY_NOTICES.md is stale; run scripts/third_party_notices.py with Python 3.\n")
        else:
            OUTPUT.write_bytes(generated)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"Could not generate third-party notices: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
