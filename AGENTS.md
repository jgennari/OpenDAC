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
    opendac-native.candidate   # only when private local reference files exist
    opendac-native.replay.json # added by --verify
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

Run `--verify` when changing firmware code, build recipes, linker or memory layout, playback/IRQ paths, or before release or bench use. It runs independent verification groups in parallel, including Virtual Nano replays, hardware Clippy and memory/output/IRQ checks, simulator Clippy and release tests, and browser and Nano smoke tests. The default build is fast and records `verification.status = "not-run"`.

Successful local verification includes the private receipt `firmware/opendac-native.replay.json` in the bundle. The standard IRQ installer can opt in to reusing matching replays with `--reuse-hardware-replay`. See [deployment](docs/deploy.md#reuse-local-hardware-replays).

`./scripts/check.sh` remains the development host suite. Use targeted `cargo test` commands for narrow changes, and still run `./scripts/build-dist.sh` before handoff whenever built artifacts change. Documentation-only changes do not require rebuilding `target/dist/`.

## Prerequisites and platform limits

- Rust 1.96.0 with `thumbv7m-none-eabi`, `wasm32-unknown-unknown` and `llvm-tools-preview` (`clang`/`clang++` are needed for the firmware MP3 decoder). `scripts/web.sh` installs the pinned `wasm-bindgen` CLI when needed.
- Python 3.12 with `pyelftools==0.32` and `unicorn==2.1.4` (the script auto-detects `target/board-venv`, `target/release-venv`, then `python3`; override with `PYTHON`). Create it with:
  ```sh
  python3 -m venv target/board-venv
  target/board-venv/bin/python -m pip install pyelftools==0.32 unicorn==2.1.4
  ```
- `--verify` also needs Node.js and Chrome/Chromium for the web smoke tests, plus `flac` and `ffmpeg` for hardware replays.
- A local build produces the host simulator archive and stable host entry only. Windows and Linux simulator archives are produced on their own runners in GitHub Actions.

## Hardware outputs are private

`firmware/opendac-native.elf` is always built with the CI hardware recipe. `firmware/opendac-native.candidate` is packaged only when the private saved reference inputs (`target/ref/NANO_*.img.raw`, `target/usb/backup-path` and its backup `slot-0.bin`) and pyelftools are present. Otherwise the manifest records the step as skipped. Keep the hardware ELF, candidate and replay receipt for bench work only and out of public website and release assets.

## References

- [Build map](docs/build-map.md#local-build-output) — artifact map and layout
- [Releases](docs/releases.md#reproduce-packaging-locally) — CI packaging and release conventions
- [Hardware build](docs/native-player-build.md) — 192 KiB bench recipe
- [Emulator guide](sim/README.md#native-desktop) — desktop and browser use
