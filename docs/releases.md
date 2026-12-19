# OpenDAC releases

A push of a `vMAJOR.MINOR.PATCH` tag starts the [release workflow](../.github/workflows/release.yml). It runs the same embedded, desktop, and browser checks as branch and pull request CI. The reusable checks workflow builds each versioned desktop archive once. The release job downloads those exact artifacts and verifies the checksums before creating a GitHub Release for the existing tag. Protect version tags against changes and restrict who can create them.

| Asset | Format | Runtime requirements |
| --- | --- | --- |
| macOS ARM64 | ZIP with `OpenDAC.app` | Apple Silicon. Ad-hoc signed and without Apple notarization. |
| Windows x86-64 | ZIP with `echolab-sim.exe` | Windows desktop and WASAPI for playback. No Authenticode signature. |
| Linux x86-64 | TAR.GZ with `echolab-sim` | Built on Ubuntu 24.04. Use a compatible glibc, X11 or XWayland, and ALSA. Live Device uses hidraw and needs permission for the device node. |
| Virtual Nano player | ZIP with player.bin, latest.json, README and notices | Open in the desktop or web Virtual Nano emulator. |

Each archive has a matching `.sha256` file. With both in the same directory, run `sha256sum -c NAME.sha256` on Linux or `shasum -a 256 -c NAME.sha256` on macOS. On Windows, compare `Get-FileHash NAME -Algorithm SHA256` against the hex digest in the sidecar.

## CI downloads and license review

Open a successful CI run and download the simulator archive for your runner or the static `OpenDAC-web` artifact. The desktop archives and web build include the bundled Liberation font license. The archives and website include [third-party notices](../THIRD_PARTY_NOTICES.md). Regenerate them with `python3 scripts/third_party_notices.py` after dependency changes. The project has no top-level source license. Before distributing builds, review project and asset provenance, the locked dependencies for the target, and which license texts and notices apply.

CI builds on GitHub-hosted ARM64 macOS and x86-64 Windows and Ubuntu. On each desktop, the packager runs a headless render as part of packaging. The Mac packaging path also verifies the code signature after extracting the ZIP. CI has no attached device and does not exercise desktop sound output or a hardware connection. On Linux, install `libasound2-dev`, `libudev-dev`, and `pkg-config` for CPAL and the `linux-static-hidraw` hidapi backend.

## Tagged player and website

Create a stable version tag on the reviewed commit. For example, after the commit has reached GitHub, run `git tag -a v1.2.3 -m "OpenDAC v1.2.3" <commit>` and `git push origin refs/tags/v1.2.3`. Use a fresh version. Branches, tag deletions and prerelease tags do not deploy.

The [player packager](../scripts/package-player.py) extracts the 152 KiB RX segment from the same integrated player ELF that passed the device replays. The [site staging step](../scripts/stage-release.py) checks the ZIP checksum, tag, commit, notices and payload hash before adding the exact bytes to the tested web artifact. Browser tests exercise boot, controls, restart and local import after a failed download. The release publishes all four archives and their checksums. OpenDAC.io preselects the bundled player in **Nano firmware & virtual SD**. Click **Run firmware** to boot it.

**Use player.bin only in Virtual Nano.** No stock image, device installer or flash procedure ships. The player still contains the [private bench USB ID](menu.md). Obtain an assigned identity before shipping firmware for physical use. Tagging authorizes the simulator release and replaces the former per-commit approval for the silent diagnostic.

### Cloudflare deployment

The GitHub environment `opendac-production` accepts version tags matching `v*.*.*`. It holds the variable `CLOUDFLARE_ACCOUNT_ID` and secret `CLOUDFLARE_API_TOKEN`. Use [Individual Workers Editor](https://developers.cloudflare.com/workers/authorization/workers/) for the existing `opendac` Worker. Keep this secret out of builds and artifact files. The workflow uploads and deploys a version without changing the existing domain or routes.

Production deployments are serialized. Older releases cannot replace a newer published version. The job compares the public homepage, manifest and player with the staged files. If deployment fails after GitHub publication, fix the problem and use **Re-run failed jobs** while the artifacts remain available. Avoid moving a released tag. For an emergency rollback see [hosting](opendac.md).

An emulator pass does not establish hardware compatibility, flash safety, or recovery. Keep the existing device identity, backup, write/readback, and recovery gates in [deployment](deploy.md) and [recovery](recovery.md) for bench work. Before offering a flashable package, independently verify physical Loader recovery, stock restoration and cold boot, and recovery from both an application crash and an interrupted write on explicitly identified hardware and Loader versions.

## Reproduce packaging locally

Run from the repository root with Rust 1.96.0 and Python 3.12. Linux also needs the system packages above. These commands build into `target/` and require no device.

```sh
python3 scripts/package-simulator.py v0.1.0
rustup target add thumbv7m-none-eabi
cargo fetch --locked
python3 -m venv target/release-venv
target/release-venv/bin/python -m pip install pyelftools==0.32 unicorn==2.1.4
PYTHON=target/release-venv/bin/python ./scripts/live-size.sh --player
target/release-venv/bin/python -B scripts/package-player.py v0.1.0
```

On Windows, run the simulator command with `python`. The firmware emulator and packager use a POSIX shell. The player archive is written to `target/dist/`. Pass `vMAJOR.MINOR.PATCH` for the artifact version. Compare each archive with the checksum from the same build.

## Static web build and BrowserQA

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
./scripts/web-smoke.sh
python3 -m http.server --directory target/web 8000
```

The web script builds with the lockfile and installs the matching `wasm-bindgen` CLI when needed. Serve the resulting `target/web/` directory over HTTP for localhost testing or HTTPS for public use. The BrowserQA script uses Node.js 20+ and npm with headless Chrome or Chromium. On Linux runners or containers that lack browser dependencies, install them with `npx --yes playwright@1.62.1 install --with-deps chromium`. BrowserQA exercises the browser simulator without attaching hardware.

## Manual GitHub Pages deployment

1. Open **Settings → Pages** and select **GitHub Actions** as the publishing source.
2. In **Settings → Environments → github-pages**, restrict deployments to the default branch.
3. Open **Actions → OpenDAC Pages → Run workflow** and select the default branch. The workflow runs BrowserQA and deploys `target/web/` with the Liberation font license. GitHub shows the site URL in the deployment environment. [GitHub Pages publishing source](https://docs.github.com/en/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site)

To use a custom domain, verify ownership through the GitHub account or organization Pages settings, then enter the domain in the repository's **Settings → Pages → Custom domain**. For a subdomain, point its DNS CNAME to `OWNER.github.io` without the repository path. For an apex domain, use the A and AAAA records or an ALIAS/ANAME listed by GitHub for your DNS provider. After DNS and certificate provisioning, enable **Enforce HTTPS**. The Pages setting supplies the domain for this Actions deployment. [GitHub Pages custom domains](https://docs.github.com/en/pages/configuring-a-custom-domain-for-your-github-pages-site/managing-a-custom-domain-for-your-github-pages-site)

The workflow needs a repository and plan with GitHub Pages enabled, and the maintainer needs access to repository settings and the domain's DNS. Deployment is manual and does not run on pushes, tags, or pull requests.
