# Agent build guide

## Local artifacts

From the repository root, run:

```sh
./scripts/build-dist.sh
```

This is the normal build after completing changes that affect any shipped artifact. It builds the host simulator, Virtual Nano player, web emulator with bundled player firmware, and hardware firmware, then atomically replaces `target/dist/`. The directory is ignored by Git and is the only current local bundle:

```text
target/dist/
  OpenDAC.app (macOS), OpenDAC (Linux), or OpenDAC.exe (Windows)
  firmware/
    player.bin
    opendac-native.elf
    opendac-native.candidate   # when private local reference files exist
    opendac-native.replay.json # when --verify passes the pinned bench replays
  web/
  archives/
  manifest.json
```

`target/dist/manifest.json` is the source of truth for version, commit, dirty state, build duration, checksums, step timings and verification status. The default version is `v0.0.0` with the full Git commit in the manifest. Pass `--version vMAJOR.MINOR.PATCH` only when reproducing a release version.

Do not hand-copy files into `target/dist/`. Do not treat `target/release/` as output: it is Cargo's build cache; `target/release/OpenDAC.app` is only a convenience wrapper copied by `scripts/mac-app.sh`. `target/firmware/` is a history of retained firmware hashes, not the current bundle. A build lock prevents concurrent `build-dist.sh` runs.

## Verification

```sh
./scripts/build-dist.sh --verify
```

Run `--verify` when changing firmware code, build recipes, linker or memory layout, playback/IRQ paths, or before release or bench use. It runs the Rust Virtual Nano replays, hardware Clippy and memory/output/IRQ checks, simulator Clippy and release tests, web smoke, and optional offline bench checks in parallel groups. After every group finishes, it runs the native callback test on the staged raw player and then the browser firmware smoke, which exercises Web Audio, prior-release rollback and restoration. The default build records `verification.status = "not-run"`.

Set `NANO_SMOKE_ROLLBACK` to a local prior-release RX image to supply the rollback fixture. By default verification fetches the pinned public v0.2.5 archive and checks its SHA-256 before extracting the RX.

For repeated verification after virtual-only changes, `REUSE_HARDWARE_REPLAY=1 ./scripts/build-dist.sh --verify` requires a matching private receipt from the previous verified local bundle. It checks ownership, manifest hashes, hardware ELF, pinned inputs and tool identities. A mismatch fails the build. Omit the variable to run the hardware replays again. The manifest identifies reuse as `hardware-bench-replay-reused`. Virtual Nano, native audio and browser checks always run afresh.

Verification automatically runs the pinned Loader and hardware replays when their local prerequisites are available. The manifest records skipped private checks and records Rust hardware results separately from the pinned receipt checks. A verification failure leaves the previous bundle in place. See the [optional bench verifier](docs/deploy.md#optional-offline-hardware-qualification).

`./scripts/check.sh` remains the development host suite. Use targeted `cargo test` commands for narrow changes, and still run `./scripts/build-dist.sh` before handoff whenever built artifacts change. Documentation-only changes do not require rebuilding `target/dist/`.

## Prerequisites and platform limits

- Rust 1.96.0 with `thumbv7m-none-eabi`, `wasm32-unknown-unknown` and `llvm-tools-preview` (`clang`/`clang++` are needed for the firmware MP3 decoder). `scripts/web.sh` installs the pinned `wasm-bindgen` CLI when needed. Packaging, image validation and memory checks are implemented by the workspace `echolab-xtask` crate; no Python environment is required.
- `--verify` also needs Node.js, Chrome/Chromium and `flac`. Downloading the default rollback fixture uses `curl` and `unzip`.
- The optional pinned bench checks need a local copy of the pinned v0.2.7 source and Python 3.12 or newer with `pyelftools==0.32` and `unicorn==2.1.4`. The pinned replay also uses `flac` and `ffmpeg`. The verifier discovers local virtual environments and supports `PYTHON`, `BENCH_TOOLS_SOURCE` and `BENCH_DATA_DIR` overrides.
- A local build produces the host simulator archive and stable host entry only. Windows and Linux simulator archives are produced on their own runners in GitHub Actions.

## Hardware outputs are private

`firmware/opendac-native.elf` is always built with the CI hardware recipe. `firmware/opendac-native.candidate` is packaged only when the private saved reference inputs (`target/ref/NANO_*.img.raw`, `target/usb/backup-path` and its backup `slot-0.bin`) are present; otherwise the manifest records the step as skipped. Keep the hardware ELF, candidate and matching replay receipt for bench work only and out of public website and release assets.

## References

- [Build map](docs/build-map.md#local-build-output) — artifact map and layout
- [Releases](docs/releases.md#reproduce-packaging-locally) — CI packaging and release conventions
- [Hardware build](docs/native-player-build.md) — 192 KiB bench recipe
- [Emulator guide](sim/README.md#native-desktop) — desktop and browser use
