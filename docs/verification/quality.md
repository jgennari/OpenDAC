# Engineering checks

## Coverage snapshot

Measured on Apple silicon with Rust 1.96.0. The baseline was a clean checkout of `d67305b`. All runs used the same reporting rules.

| Area | Before | After | What ran |
|---|---:|---:|---|
| Shared Rust core | 93.5% | 93.5% | 789 of 844 instrumented lines |
| Board Rust models | 98.2% | 98.2% | 1,330 of 1,354 instrumented lines |
| Mac simulator | 51.4% | 88.1% | 1,588 of 1,802 instrumented lines |

These historical measurements predate the move to firmware emulation. Current tests cover [desktop events](../../sim/src/tests.rs), [PCM output](../../sim/src/queue/tests.rs) and [linked firmware](../../sim/tests/nano.rs). The linked firmware tests require a player build.

Rust percentages count line records emitted by LLVM in the three source trees. The [xtask summary](../../xtask/src/coverage.rs) skips board binaries, `tests.rs` and rustfmt-formatted inline `mod tests` blocks. The raw LCOV file retains inline tests. Code omitted from host builds, including target-only startup paths, has no host coverage measurement. Matching percentages can conceal new tests for already executed lines. Coverage is a guide to where tests are missing; review the behavior each test asserts before adding percentage gates.

## Run locally

Run `./scripts/check.sh` for host formatting, Clippy, tests and a CLI smoke check. Use `./scripts/lint-board.sh` for the two release-mode Cortex-M3 configurations. The regular GitHub checks run linked firmware replays for both players and the `opendac-xtask` packaging, memory, image and recovery tests. [Board checks](../../board/README.md) · [CI configuration](../../.github/workflows/check.yml)

[Run coverage on GitHub](https://github.com/jgennari/OpenDAC/actions/workflows/coverage.yml) when reviewing substantial changes. Choose **Run workflow** and open the job summary or download the coverage artifact. The manual job keeps instrumentation and tool installation out of the release path.

For the same report on a Mac, use the repository root and the default Cargo target directory.

```sh
rustup target add thumbv7m-none-eabi
rustup component add llvm-tools-preview
cargo install --locked cargo-llvm-cov --version 0.9.4
./scripts/coverage.sh
```

The report writes `target/coverage/host.lcov` and prints the xtask summary.

## Review priorities

1. Check actual OS event delivery, window drawing, audio-device changes and callback timing during a live Mac session. The deterministic tests run without a visible window or audible output.
2. Keep media removal, invalid descriptors, failed transfers and out-of-bounds emulator writes in the regression suite. The physical SD adapter still needs a reliable media-change signal.
3. Check the linked low-RX and Core A stack margins after changes to shared rendering or playback. Both player profiles reserve the final 4 KiB of RX for the boot proof. [Metrics, gates and baseline](metrics.md)
4. Use `cargo audit` when updating the lockfile and `actionlint` when editing workflows. Review pinned GitHub Action revisions during dependency updates.
