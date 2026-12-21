#!/bin/sh
# Host linting misses the firmware's target_os = "none" paths.
set -eu
cd "$(dirname "$0")/.."
for feature in player audio-engine-output-irq; do
    cargo clippy --locked --release --target thumbv7m-none-eabi \
        -p opendac -p opendac-board --lib --bin player --features "$feature" -- -D warnings
done
