#!/bin/sh
# Run the host checks from any directory.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo test --offline --locked --workspace
cargo run --offline --locked --quiet -p echolab-sim -- --help
./scripts/dac-size.sh
