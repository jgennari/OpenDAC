# Nano bench deployment and recovery

Use the private [192 KiB hardware player recipe](firmware/native-player-build.md) for Echo Nano bench work. Preserve the exact ELF and candidate, original slot backups, golden Live pair, pinned baseline player, Loader references and full slot readbacks. Keep these inputs local. The public 152 KiB player is for Virtual Nano.

The v0.2.7 [pinned installation and rollback procedures](history/pinned-deploy.md) document the retired installer and the observed HW 1.0.0 runs. Review the [recovery evidence](recovery.md) before bench work. The offline checks exercise saved inputs and simulated devices. Physical Loader return, playback and measured analog output have separate evidence.

## Optional offline hardware qualification

Run the verifier on the exact unstripped `menu192-native` ELF you intend to qualify. It reads the pinned v0.2.7 tooling from the sibling `../EchoLab` repository at commit `df1593618091516e51ef7fc995c5499cdf129357`. Each invocation extracts the needed files to a private temporary checkout under this worktree’s `target/`. Loader fixtures and the installed-reference backup pointer default to `../EchoLab/target` and are read in place. Set `BENCH_TOOLS_SOURCE` and `BENCH_DATA_DIR` for other existing local locations.

```sh
./scripts/bench-verify.sh loader --elf "$elf"
./scripts/bench-verify.sh replay --elf "$elf" --receipt "$staging/firmware/opendac-native.replay.json"
```

The Loader check verifies the pinned installed slot and replays every saved `ref/NANO_*.img.raw` against the stock backup and the supplied ELF up to Reset. The replay command requires the standard route 2 build. It runs the idle output profile, IRQ restart, unmute fault and stuck output checks in parallel with up to four workers. All four must pass before it writes a private receipt. Keep the receipt with its matching ELF and local bundle manifest.

The optional verifier needs Python 3.12 or later with `pyelftools==0.32` and `unicorn==2.1.4`. It can use the existing sibling bench venv or an interpreter selected with `PYTHON`. The receipt run also uses `flac`, `ffmpeg` and Rust’s `llvm-tools-preview`. Exit 77 means prerequisites were unavailable. A rejected input or failure in a replay exits with an error. Both checks run offline using saved files and simulated devices.

## Private gain-sweep build

Run `./scripts/build-dist.sh --verify` to build and verify the normal distribution. Build and check the opt-in gain-sweep image with a separate Cargo target directory:

```sh
CARGO_TARGET_DIR=target/bench026/unity ./scripts/native-player.sh build --bench-gain
CARGO_TARGET_DIR=target/bench026/unity ./scripts/native-player.sh check --bench-gain
```

Keep the private gain-sweep ELF and candidate outside `target/dist/` and public release assets. The [bench gain record](history/bench-gain.md) describes the saved unloaded scope run.
