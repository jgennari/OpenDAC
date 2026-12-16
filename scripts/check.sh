#!/bin/sh
# Run from any directory. Keep host dependencies out of both embedded builds.
set -eu
cd "$(dirname "$0")/.."
python3 -B -m unittest discover -s board/recovery -v
python3 -B -m unittest discover -s scripts -p test_power_bench.py -v
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --release --target thumbv7m-none-eabi -p echolab -p echolab-board --lib
cargo run --locked --quiet -p echolab-sim -- --oled "${CARGO_TARGET_DIR:-target}/smoke.png" select next back
