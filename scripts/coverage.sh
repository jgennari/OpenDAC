#!/bin/sh
# Local, offline fixtures only. See docs/verification/quality.md for dependencies.
set -eu
cd "$(dirname "$0")/.."
root=$(pwd)
xtask() {
    cargo run --offline --locked --quiet --target-dir "$root/target" -p opendac-xtask -- "$@"
}
out="$PWD/target/coverage"
mkdir -p "$out"
cargo llvm-cov --workspace --locked --lcov --output-path "$out/host.lcov"
xtask coverage-summary "$out/host.lcov"
