# OpenDAC releases

The v0.2.3 cleanup covers the two retained player builds, their shared shipping UI and the Virtual Nano stack fix. The manual GitHub Pages workflow is removed from the release setup. [Build map](build-map.md#v023-cleanup)

A push of a `vMAJOR.MINOR.PATCH` tag starts the [release workflow](../.github/workflows/release.yml). It runs the same two firmware checks, desktop jobs, and browser checks as branch and pull request CI. The reusable checks workflow builds each versioned desktop archive once. The release job downloads those exact artifacts and verifies the checksums before creating a GitHub Release for the existing tag. Protect version tags against changes and restrict who can create them.

The v0.2.5 tag produces these downloads. Later tags replace `v0.2.5` in each name.

| GitHub Release archive | Contents | Runtime requirements |
| --- | --- | --- |
| `opendac-simulator-macos-arm64-v0.2.5.zip` | `opendac-simulator-macos-arm64-v0.2.5/OpenDAC.app` | Apple Silicon. Ad-hoc signed and without Apple notarization. |
| `opendac-simulator-windows-x86_64-v0.2.5.zip` | `opendac-simulator-windows-x86_64-v0.2.5.exe` in the matching folder | Windows desktop and WASAPI for playback. No Authenticode signature. |
| `opendac-simulator-linux-x86_64-v0.2.5.tar.gz` | `opendac-simulator-linux-x86_64-v0.2.5` in the matching folder | Built on Ubuntu 24.04. Use a compatible glibc, X11 or XWayland, and ALSA. Live Device uses hidraw and needs permission for the device node. |
| `opendac-player-v0.2.5.zip` | `opendac-player-v0.2.5.bin`, `latest.json`, README and notices | Open in desktop or web Virtual Nano. |

Each archive has a matching `.sha256` file. With both in the same directory, run `sha256sum -c NAME.sha256` on Linux or `shasum -a 256 -c NAME.sha256` on macOS. On Windows, compare `Get-FileHash NAME -Algorithm SHA256` against the hex digest in the sidecar.

## CI downloads and license review

Open a successful CI run and download the emulator archive for your runner or the static `opendac-web-TAG` artifact. Tagged Actions runs use the release tag in artifact names, including `opendac-release-site-TAG` for the staged site. Branch and pull request builds use `v0.0.0` for desktop and web artifacts. The desktop archives and web build include the bundled Liberation font license. The archives and website include [third-party notices](../THIRD_PARTY_NOTICES.md). Regenerate them with `python3 scripts/third_party_notices.py` after dependency changes. The project has no top-level source license. Before distributing builds, review project and asset provenance, the locked dependencies for the target, and which license texts and notices apply.

CI builds on GitHub-hosted ARM64 macOS and x86-64 Windows and Ubuntu. Desktop CI runs headless rendering tests. The packager verifies the native build and checks the signature after extracting the Mac ZIP. CI has no attached device and does not exercise desktop sound output or a hardware connection. On Linux, install `libasound2-dev`, `libudev-dev`, and `pkg-config` for CPAL and the `linux-static-hidraw` hidapi backend.

## Tagged player and website

Create a stable version tag on the reviewed commit. For example, after the commit has reached GitHub, run `git tag -a v1.2.3 -m "OpenDAC v1.2.3" <commit>` and `git push origin refs/tags/v1.2.3`. Use a fresh version. Branches, tag deletions and prerelease tags do not deploy.

The player packager extracts the 152 KiB RX segment from the Virtual Nano ELF checked by the linked firmware replays. The site staging step checks the ZIP checksum, tag, commit, notices and payload hash before adding the exact bytes to the tested web artifact. Browser tests exercise boot, controls, restart and local import after a failed download. The release workflow publishes all four archives and their checksums. OpenDAC.io automatically boots the bundled player at the stable `/firmware/player.bin` URL. Site staging also accepts older `OpenDAC-player-TAG.zip` archives containing `player.bin` or `opendac-player.bin`. Expand **Firmware & virtual SD** to switch builds. [Player packager](../scripts/package-player.py) · [Site staging script](../scripts/stage-release.py)

**Use `opendac-player-TAG.bin` only in Virtual Nano.** The v0.2.6 standard hardware IRQ build uses `menu192-native` (192 KiB), boots idle on codec IRQ route 2, and remains private for bench work. The separate NTG2 image reproduces the earlier gain sweeps. The unloaded full-scale result comes from that private image, and physical installation of the standard build requires its own record. Tagged CI records the runner-local name `opendac-native-TAG.elf` in the hardware job summary. The public GitHub Release contains the Virtual Nano player and the three simulators. Release packaging uses `live-player` with `menu152-player` (152 KiB). The player still contains the [private bench USB ID](menu.md). Obtain an assigned identity before shipping firmware for physical use. [Build map](build-map.md) · [Physical qualification gates](recovery.md#evidence-needed-to-revisit-the-decision)

### Cloudflare deployment

The GitHub environment `opendac-production` accepts version tags matching `v*.*.*`. It holds the variable `CLOUDFLARE_ACCOUNT_ID` and secret `CLOUDFLARE_API_TOKEN`. Use [Individual Workers Editor](https://developers.cloudflare.com/workers/authorization/workers/) for the existing `opendac` Worker. Keep this secret out of builds and artifact files. The workflow uploads and deploys a version without changing the existing domain or routes.

Production deployments are serialized. Older releases cannot replace a newer published version. The job compares the public homepage, manifest and player with the staged files. If deployment fails after GitHub publication, fix the problem and use **Re-run failed jobs** while the artifacts remain available. Avoid moving a released tag. For an emergency rollback see [hosting](opendac.md).

GitHub reports Pages disabled for this repository (`has_pages: false`). The former manual Pages procedure is historical. OpenDAC.io continues to use Cloudflare Workers Static Assets. [v0.2.2 Pages procedure](https://github.com/jgennari/OpenDAC/blob/v0.2.2/docs/releases.md#manual-github-pages-deployment)

An emulator pass does not establish hardware compatibility, flash safety, or recovery. Keep the existing device identity, backup, write/readback, and recovery gates in [deployment](deploy.md) and [recovery](recovery.md) for bench work. Before offering a flashable package, independently verify physical Loader recovery, stock restoration and cold boot, and recovery from both an application crash and an interrupted write on explicitly identified hardware and Loader versions.

## Reproduce packaging locally

Run from the repository root with Rust 1.96.0 and Python 3.12. Linux also needs the system packages above. These commands build into `target/` and require no device.

For a complete local bundle, use the single entry point:

```sh
./scripts/build-dist.sh           # fast artifact build
./scripts/build-dist.sh --verify  # add exhaustive firmware, browser and simulator verification
```

It stages all local artifacts and atomically replaces `target/dist/` with the stable host app/binary, `firmware/player.bin`, `firmware/opendac-native.elf` (and `.candidate` when private reference inputs exist), `web/` with the freshly bundled player, `archives/` and `manifest.json`. Local builds use version `v0.0.0` with the commit recorded in the manifest; pass `--version vMAJOR.MINOR.PATCH` to reproduce a release version. Windows and Linux simulator archives still come from their own CI runners. See [AGENTS.md](../AGENTS.md) and the [build map](build-map.md#local-build-output).

The individual packagers remain available when rebuilding one artifact:

```sh
python3 scripts/package-simulator.py v0.1.0
rustup target add thumbv7m-none-eabi
cargo fetch --locked
python3 -m venv target/release-venv
target/release-venv/bin/python -m pip install pyelftools==0.32 unicorn==2.1.4
CARGO_TARGET_DIR=target/live-player-verify PYTHON=target/release-venv/bin/python ECHOLAB_REFRESH_SIM=0 ./scripts/live-size.sh --player
target/release-venv/bin/python -B scripts/package-player.py v0.1.0
```

On Windows, run the emulator command with `python`. The firmware emulator and packager use a POSIX shell. The player packager reads the ELF under `target/live-player-verify/` and writes the archive to `target/dist/`. Pass `vMAJOR.MINOR.PATCH` for the artifact version. Compare each archive with the checksum from the same build. Direct packagers can leave older files in `target/dist/`; `scripts/build-dist.sh` replaces the whole directory cleanly.

## Static web build and BrowserQA

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
./scripts/web-smoke.sh
python3 -m http.server --directory target/web 8000
```

The web script builds with the lockfile and installs the matching `wasm-bindgen` CLI when needed. Serve the resulting `target/web/` directory over HTTP for localhost testing or HTTPS for public use. The BrowserQA script uses Node.js 20+ and npm with headless Chrome or Chromium. On Linux runners or containers that lack browser dependencies, install them with `npx --yes playwright@1.62.1 install --with-deps chromium`. BrowserQA exercises the browser emulator without attaching hardware.
