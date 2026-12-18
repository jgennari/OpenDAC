# Engineering checks

## Coverage snapshot

Measured on Apple silicon with Rust 1.96.0 and Python 3.12. The baseline was a clean checkout of `d67305b`. All runs used the same reporting rules.

| Area | Before | After | What ran |
|---|---:|---:|---|
| Shared Rust core | 93.5% | 93.5% | 789 of 844 instrumented lines |
| Board Rust models | 98.2% | 98.2% | 1,330 of 1,354 instrumented lines |
| Mac simulator | 51.4% | 88.1% | 1,588 of 1,802 instrumented lines |
| Python validators | 58% | 73% | Combined statement and branch coverage |

The full-case snapshot tests brought simulator coverage to 73.9% at `76d0548`. The next pass reached 88.1% by exercising window input, music transport and audio callbacks. Run `cargo test --locked -p echolab-sim` on a Mac to reproduce the silent tests.

- [Desktop events](../sim/src/tests.rs) use winit events and an explicit clock. Keyboard cases supply the physical key fields directly because winit keeps platform data private. The suite checks rotation during a held key, pointer capture, scrolling, focus loss, folder drops and sleep deadlines.
- [Queue tests](../sim/src/queue/tests.rs) replace the AudioToolbox calls at the FFI boundary. They drive the production callback through allocated buffers, retuning, draining, errors and disposal. The failed-disposal case checks that a late callback still has a valid context.
- [Music tests](../sim/src/music_audio.rs) initialize a real AVAudioPlayer from decoded stereo PCM and check duration, channel count and gain without playing it. A fake player controls start, pause, resume and completion. [Transport tests](../sim/src/library.rs) check the user-visible failure and retry paths.

Rust percentages count line records emitted by LLVM in the three source trees. The [summary](../scripts/coverage_summary.py) skips board binaries, `tests.rs` and rustfmt-formatted inline `mod tests` blocks. The raw LCOV file retains inline tests. Code omitted from host builds, including target-only startup paths, has no host coverage measurement. Matching percentages can conceal new tests for already executed lines.

Python measures the recovery and image unit suites, including synthetic verifier programs. It excludes test modules and the optional private loader replay. CLI subprocesses, separate emulation runs and research scripts are outside this figure. Coverage is a guide to where tests are missing. Review the behavior each test asserts before adding percentage gates.

## Run locally

Run `./scripts/check.sh` for host formatting, Clippy, workspace tests, embedded library builds and OLED smoke checks. Run `./scripts/lint-board.sh` for release-mode Cortex-M3 binaries and the optional rocker menu. Use the [board instructions](../board/README.md) for instruction-level emulation. All three paths run in the regular GitHub checks.

[Run coverage on GitHub](https://github.com/jgennari/OpenDAC/actions/workflows/coverage.yml) when reviewing substantial changes. Choose **Run workflow** and open the job summary or download the coverage artifact. The manual job keeps instrumentation and tool installation out of the release path.

For the same report on a Mac, use the repository root and the default Cargo target directory.

```sh
rustup target add thumbv7m-none-eabi
rustup component add llvm-tools-preview
cargo install --locked cargo-llvm-cov --version 0.9.4
python3.12 -m venv target/coverage-venv
target/coverage-venv/bin/python -m pip install coverage==7.18.0 pyelftools==0.32 unicorn==2.1.4
PYTHON=target/coverage-venv/bin/python ./scripts/coverage.sh
```

The report writes `target/coverage/host.lcov` and `target/coverage/python.data`. Python tests build on a local Hello ELF. The optional loader replay skips when its private fixture is absent.

## Review priorities

1. Check actual OS event delivery, window drawing, audio-device changes and callback timing during a live Mac session. The deterministic tests run without a visible window or audible output.
2. Keep media removal, invalid descriptors, failed transfers and out-of-bounds emulator writes in the regression suite. The physical SD adapter still needs a reliable media-change signal.
3. Check compiled sizes after changes to shared rendering. The silent menu has only 204 bytes left in its 16 KiB image on the measured toolchain. The compact playback proof uses 24,380 bytes and remains emulator-only.
4. Use `cargo audit` when updating the lockfile and `actionlint` when editing workflows. Review pinned GitHub Action revisions during dependency updates. The embedded crates currently depend only on workspace code.
