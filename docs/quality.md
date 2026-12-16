# Engineering checks

## Coverage snapshot

Measured on Apple silicon with Rust 1.96.0 and Python 3.12. The baseline was a clean checkout of `d67305b`. Both runs used the same reporting rules.

| Area | Before | After | What ran |
|---|---:|---:|---|
| Shared Rust core | 93.5% | 93.5% | 789 of 844 instrumented lines |
| Board Rust models | 98.2% | 98.2% | 1,330 of 1,354 instrumented lines |
| Mac simulator | 51.4% | 73.9% | 1,264 of 1,711 instrumented lines |
| Python validators | 58% | 73% | Combined statement and branch coverage |

The simulator gain came mostly from exercising the full case renderer through the CLI. The new test checks that the red wheel starts on the left and moves right on rotation. Small rasterization differences are allowed. The highest remaining concentrations of unexecuted simulator lines are window events in `main.rs`, the AudioToolbox queue and native music playback.

Rust percentages count line records emitted by LLVM in the three source trees. The [summary](../scripts/coverage_summary.py) skips board binaries, `tests.rs` and rustfmt-formatted inline `mod tests` blocks. The raw LCOV file retains inline tests. Code omitted from host builds, including target-only startup paths, has no host coverage measurement. Matching percentages can conceal new tests for already executed lines.

Python measures the recovery and image unit suites, including synthetic verifier programs. It excludes test modules and the optional private loader replay. CLI subprocesses, separate emulation runs and research scripts are outside this figure. Coverage is a guide to where tests are missing. Review the behavior each test asserts before adding percentage gates.

## Run locally

Run `./scripts/check.sh` for host formatting, Clippy, workspace tests, embedded library builds and OLED smoke checks. Run `./scripts/lint-board.sh` for release-mode Cortex-M3 binaries and the optional rocker menu. Use the [board instructions](../board/README.md) for instruction-level emulation. All three paths run in the regular GitHub checks.

[Run coverage on GitHub](https://github.com/jgennari/EchoLab/actions/workflows/coverage.yml) when reviewing substantial changes. Choose **Run workflow** and open the job summary or download the coverage artifact. The manual job keeps instrumentation and tool installation out of the release path.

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

1. Exercise the simulator's native pause, completion and queue teardown with a controllable audio backend. Headless tests cover decoding and UI state transitions. Live callbacks still need separate checks.
2. Keep media removal, invalid descriptors, failed transfers and out-of-bounds emulator writes in the regression suite. The physical SD adapter still needs a reliable media-change signal.
3. Check compiled sizes after changes to shared rendering. The silent menu has only 204 bytes left in its 16 KiB image on the measured toolchain. The compact playback proof uses 24,380 bytes and remains emulator-only.
4. Use `cargo audit` when updating the lockfile and `actionlint` when editing workflows. Review pinned GitHub Action revisions during dependency updates. The embedded crates currently depend only on workspace code.
