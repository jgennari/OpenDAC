# OpenDAC releases

A push of a `vMAJOR.MINOR.PATCH` tag starts the [release workflow](../.github/workflows/release.yml). It runs the same embedded, desktop, and browser checks as branch and pull request CI. The reusable checks workflow builds each versioned desktop archive once. The release job downloads those exact artifacts and verifies the checksums before creating a GitHub Release for the existing tag. Protect version tags against changes and restrict who can create them.

| Asset | Format | Runtime requirements |
| --- | --- | --- |
| macOS ARM64 | ZIP with `OpenDAC.app` | Apple Silicon. Ad-hoc signed and without Apple notarization. |
| Windows x86-64 | ZIP with `echolab-sim.exe` | Windows desktop and WASAPI for playback. No Authenticode signature. |
| Linux x86-64 | TAR.GZ with `echolab-sim` | Built on Ubuntu 24.04. Use a compatible glibc, X11 or XWayland, and ALSA. Live Device uses hidraw and needs permission for the device node. |
| Experimental firmware, if separately approved | ZIP with a raw Cortex-M3 RX binary and warning | Intended for offline inspection. See the firmware section below. |

Each archive has a matching `.sha256` file. With both in the same directory, run `sha256sum -c NAME.sha256` on Linux or `shasum -a 256 -c NAME.sha256` on macOS. On Windows, compare `Get-FileHash NAME -Algorithm SHA256` against the hex digest in the sidecar.

## CI downloads and license review

Open a successful CI run and download the simulator archive for your runner or the static `OpenDAC-web` artifact. The desktop archives and web build include the bundled Liberation font license. The archives and website include [third-party notices](../THIRD_PARTY_NOTICES.md). Regenerate them with `python3 scripts/third_party_notices.py` after dependency changes. The project has no top-level source license. Before distributing builds, review project and asset provenance, the locked dependencies for the target, and which license texts and notices apply.

CI builds on GitHub-hosted ARM64 macOS and x86-64 Windows and Ubuntu. On each desktop, the packager runs a headless render as part of packaging. The Mac packaging path also verifies the code signature after extracting the ZIP. CI has no attached device and does not exercise desktop sound output or a hardware connection. On Linux, install `libasound2-dev`, `libudev-dev`, and `pkg-config` for CPAL and the `linux-static-hidraw` hidapi backend.

## Experimental firmware

**Keep the experimental firmware binary off the device. A failed boot can leave the player unusable.** The optional public archive contains the RX bytes from the Cortex-M3 `menu` ELF built with `--no-default-features --features legacy-menu,rocker`. It implements a silent OLED menu with wheel and ADC rocker input. It ships as a raw RX binary at `0x03050000` plus a README with source revision, features, size, and RX checksum. The full slot, updater, and flash tools stay on the bench.

The exact packaged build runs through the existing 16 KiB linker and ELF checks and the Unicorn OLED, wheel, ADC and fault-path replay against the native implementation. The packager extracts RX from one executable load segment and checks the canonical slot in memory. The build uses no stock slot or vendor loader data. It excludes the `live-stock` path and the USB-enabled profiles, which use shared private bench VID/PID `1209:0001`. See [the menu's redistribution restriction](menu.md) and [the slot verifier](../board/image/nano.py).

Version tags publish the simulator by default. To attach an experimental firmware archive, first review the exact commit and confirm authorization for its redistribution. In **Settings → Secrets and variables → Actions → Variables**, set the repository variable `ECHOLAB_FIRMWARE_APPROVED_SHA` to that commit's full SHA before pushing its version tag. For an annotated tag, use the commit SHA from `git rev-parse vMAJOR.MINOR.PATCH^{commit}`. The workflow compares it to the checked-out commit. A missing or different value produces a simulator-only release. Remove the variable after the approved release. The optional firmware download remains an offline inspection artifact.

An emulator pass does not establish hardware compatibility, flash safety, or recovery. Keep the existing device identity, backup, write/readback, and recovery gates in [deployment](deploy.md) and [recovery](recovery.md) for bench work. Before offering a flashable package, independently verify physical Loader recovery, stock restoration and cold boot, and recovery from both an application crash and an interrupted write on explicitly identified hardware and Loader versions.

## Reproduce packaging locally

Run from the repository root with Rust 1.96.0 and Python 3.12. Linux also needs the system packages above. These commands build into `target/` and require no device.

```sh
python3 scripts/package-simulator.py v0.1.0
rustup target add thumbv7m-none-eabi
cargo fetch --locked
python3 -m venv target/release-venv
target/release-venv/bin/python -m pip install pyelftools==0.32 unicorn==2.1.4
target/release-venv/bin/python -B scripts/package-firmware.py v0.1.0
```

On Windows, run the simulator command with `python`. The firmware emulator and packager use a POSIX shell. Both packaging scripts accept `--dist PATH` to override `target/dist/`. Pass `vMAJOR.MINOR.PATCH` for the artifact version. Compare each archive with the checksum from the same build.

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
