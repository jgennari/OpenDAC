# OpenDAC releases

The public release includes the three desktop emulator archives, the standalone player and the player ZIP. [Build map](build-map.md)

A push of a `vMAJOR.MINOR.PATCH` tag starts the [release workflow](../.github/workflows/release.yml). It runs the same two firmware checks, desktop jobs, and browser checks as branch and pull request CI. The reusable checks workflow builds each versioned desktop archive once. The release job downloads those exact artifacts and verifies the checksums before creating a GitHub Release for the existing tag. Protect version tags against changes and restrict who can create them.

Each download includes the release tag in its name.

| GitHub Release archive | Contents | Runtime requirements |
| --- | --- | --- |
| `opendac-simulator-macos-arm64-TAG.zip` | `opendac-simulator-macos-arm64-TAG/OpenDAC.app` | Apple Silicon. Ad-hoc signed and without Apple notarization. |
| `opendac-simulator-windows-x86_64-TAG.zip` | `opendac-simulator-windows-x86_64-TAG.exe` in the matching folder | Windows desktop and WASAPI for playback. No Authenticode signature. |
| `opendac-simulator-linux-x86_64-TAG.tar.gz` | `opendac-simulator-linux-x86_64-TAG` in the matching folder | Built on Ubuntu 24.04. Use a compatible glibc, X11 or XWayland, and ALSA. Connected Device uses hidraw and needs permission for the device node. |
| `opendac-player-TAG.zip` | `opendac-player-TAG.bin`, `latest.json`, README and notices | Same 11 MiB slot as the direct download. |
| `opendac-player-TAG.bin` | Standalone player, also served by OpenDAC.io | Virtual Nano or experimental Echo Nano HW 1.0.0 Loader. |

Each archive and the standalone player have a matching `.sha256` file. With both in the same directory, run `sha256sum -c NAME.sha256` on Linux or `shasum -a 256 -c NAME.sha256` on macOS. On Windows, compare `Get-FileHash NAME -Algorithm SHA256` against the hex digest in the sidecar.

Before tagging, require [two consecutive Chromium passes](development/055-browser.md) on the same staged candidate in `./scripts/build-dist.sh --verify` and on the pushed branch. Check the WAV and FLAC metrics on both runs.

## CI downloads and license review

Open a successful CI run and download the emulator archive for your runner or the static `opendac-web-TAG` artifact. Tagged Actions runs use the release tag in artifact names, including `opendac-release-site-TAG` for the staged site. Branch and pull request builds use `v0.0.0` for desktop and web artifacts. The desktop archives and web build include the bundled Liberation font license. The archives and website include [third-party notices](../THIRD_PARTY_NOTICES.md). Regenerate them with `cargo run --offline --locked --quiet -p opendac-xtask -- third-party-notices` after dependency changes; CI checks the file with `--check`. The project has no top-level source license. Before distributing builds, review project and asset provenance, the locked dependencies for the target, and which license texts and notices apply.

CI builds on GitHub-hosted ARM64 macOS and x86-64 Windows and Ubuntu. Desktop CI runs headless rendering tests. The packager verifies the native build and checks the signature after extracting the Mac ZIP. CI has no attached device and does not exercise desktop sound output or a hardware connection. On Linux, install `libasound2-dev`, `libudev-dev`, and `pkg-config` for CPAL and the `linux-static-hidraw` hidapi backend.

## Release notes

Keep pending changes under `## Unreleased` in [CHANGELOG.md](../CHANGELOG.md). Before tagging, review the commits since the last release. Move the changes that will ship into a section headed exactly `## vMAJOR.MINOR.PATCH`, newest first. Use `###` for groups within a release. Include migration steps when commands or filenames change.

Preview the entry from the repository root using Node.js 24. For example, to check the previous release, run `node scripts/release-notes.mjs v0.3.1`. Substitute the new version and review the output before committing. A missing, duplicate or blank entry blocks publication. Run `node --test scripts/tests/release-notes.test.mjs` to check the extractor.

Commit and push the changelog with the release changes. Verify that commit on GitHub before tagging it. The workflow reads the entry from the verified commit and includes it with the download instructions, Virtual Nano warning and GitHub-generated notes. Check the published body with `gh release view "$version" --json body --jq .body`. Later changes on the branch do not update published notes.

## Tagged player and website

Create a stable version tag on the reviewed commit. For example, after the commit has reached GitHub, run `git tag -a v1.2.3 -m "OpenDAC v1.2.3" <commit>` and `git push origin refs/tags/v1.2.3`. Use a fresh version. Branches, tag deletions and prerelease tags do not deploy.

The player packager takes both payloads from the verified split ELF used by the linked firmware replays. The download keeps the `opendac-player-TAG.bin` filename. Its 11 MiB RKnanoFW slot contains resident Core A RX and a 96 KiB companion. Verify the standalone download, ZIP member and deployed player are identical. The `release-site` job checks the ZIP checksum, tag, commit, notices, payload hash and player capacity before adding the exact bytes to the web artifact. The reusable workflow exports the staged player's byte length alongside its hash and commit. Publication and deployment both check the binary length and numeric manifest size against that output, along with the hash, tag and commit. Site staging and browser smoke tests can run while other checks finish. Publication depends on the full checks workflow. OpenDAC.io automatically boots the bundled player at the stable `/firmware/player.bin` URL. Use the **Firmware** controls below the emulator to switch builds. [Player packager](../xtask/src/package_player.rs) · [Site staging command](../xtask/src/stage_release.rs)

Run `./scripts/check-cleanup.sh` and `sh ./scripts/tests/check-cleanup.sh` locally to validate the guard against literal manifest size checks in workflow files.

**Hardware installation remains experimental.** See [deployment and rollback](deploy.md) before using the shared player on Echo Nano HW 1.0.0. Only the standard release image is public. Keep gain variants, Loader inputs, device backups and replay receipts private. Historical ODP1 images cannot be flashed. [USB identity](history/menu.md) · [Build map](build-map.md) · [Physical qualification gates](recovery.md#evidence-needed-to-revisit-the-decision)

### Cloudflare deployment

The GitHub environment `opendac-production` accepts version tags matching `v*.*.*`. It holds the variable `CLOUDFLARE_ACCOUNT_ID` and secret `CLOUDFLARE_API_TOKEN`. Use [Individual Workers Editor](https://developers.cloudflare.com/workers/authorization/workers/) for the existing `opendac` Worker. Keep this secret out of builds and artifact files. The workflow uploads and deploys a version without changing the existing domain or routes.

Production deployments are serialized. Older releases cannot replace a newer published version. The job compares the public homepage, manifest and player with the staged files. If deployment fails after GitHub publication, fix the problem and use **Re-run failed jobs** while the artifacts remain available. Avoid moving a released tag. For an emergency rollback see [hosting](history/opendac.md).

GitHub reports Pages disabled for this repository (`has_pages: false`). The former manual Pages procedure is historical. OpenDAC.io continues to use Cloudflare Workers Static Assets. [v0.2.2 Pages procedure](https://github.com/jgennari/OpenDAC/blob/v0.2.2/docs/releases.md#manual-github-pages-deployment)

An emulator pass does not establish hardware compatibility, flash safety, or recovery. Keep the existing device identity, backup, write/readback, and recovery gates in [deployment](deploy.md) and [recovery](recovery.md) for bench work. Before offering a flashable package, independently verify physical Loader recovery, stock restoration and cold boot, and recovery from both an application crash and an interrupted write on explicitly identified hardware and Loader versions.

## Reproduce packaging locally

Run from the repository root with Rust 1.96.0. Linux also needs the system packages above. These commands build into `target/` and require no device.

For a complete local bundle, use the single entry point:

```sh
./scripts/build-dist.sh           # fast artifact build
./scripts/build-dist.sh --verify  # add exhaustive firmware, browser and simulator verification
```

It stages all local artifacts and atomically replaces `target/dist/` with the stable host app/binary, `firmware/player.bin`, `firmware/opendac-player.elf` (plus the private `.candidate` when its inputs exist and `.replay.json` after successful hardware replay verification), `web/` with the freshly bundled player, `archives/` and `manifest.json`. Local builds use version `v0.0.0` with the commit recorded in the manifest; pass `--version vMAJOR.MINOR.PATCH` to reproduce a release version. Windows and Linux simulator archives still come from their own CI runners. See [AGENTS.md](../AGENTS.md) and the [build map](build-map.md#local-build-output).

The individual packagers remain available when rebuilding one artifact:

```sh
cargo run --offline --locked --quiet -p opendac-xtask -- package-simulator v0.1.0
rustup target add thumbv7m-none-eabi
cargo fetch --locked
./scripts/player.sh build
cargo run --offline --locked --quiet -p opendac-xtask -- \
  package-player v0.1.0 --elf "$(./scripts/player.sh path)"
```

The firmware emulator and packager use a POSIX shell on desktop hosts. The player packager reads the split ELF printed by `player.sh path` and writes the archive to `target/dist/`. Keep the linked ELF’s sibling `cal.elf` for CAL symbols used by developer audits. Pass `vMAJOR.MINOR.PATCH` for the artifact version. Compare each archive with the checksum from the same build. Direct packagers can leave older files in `target/dist/`; `scripts/build-dist.sh` replaces the whole directory cleanly.

## Static web build and BrowserQA

```sh
rustup target add wasm32-unknown-unknown
./scripts/web.sh
./scripts/web-smoke.sh
npx --yes http-server target/web -p 8000 -a 127.0.0.1
```

The web script builds with the lockfile and installs the matching `wasm-bindgen` CLI when needed. Serve the resulting `target/web/` directory over HTTP for localhost testing or HTTPS for public use; the preview command uses Node.js. The BrowserQA script uses Node.js 20+ and npm with headless Chrome or Chromium. On Linux runners or containers that lack browser dependencies, install them with `npx --yes playwright@1.62.1 install --with-deps chromium`. BrowserQA exercises the browser emulator without attaching hardware. Release smoke tests also simulate WebUSB backup, install and restore. Verify the live Install on Nano button and the USB permissions policy after deployment. See the [installer limits](deploy.md#website-first-install-and-restore).
