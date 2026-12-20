#!/bin/sh
# Run the host checks from any directory.
set -eu
cd "$(dirname "$0")/.."
python3 -B -m unittest discover -s board/recovery -v
python3 -B -m unittest discover -s scripts -p test_power_bench.py -v
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo run --locked --quiet -p echolab-sim -- --help
