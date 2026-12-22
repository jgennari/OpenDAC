#!/bin/sh
# Host linting misses the firmware's target_os = "none" paths.
set -eu
cd "$(dirname "$0")/.."
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p opendac -p opendac-board --lib --bin player --features audio-engine-output-irq -- -D warnings
