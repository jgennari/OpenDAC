#!/bin/sh
# Host linting misses the firmware's target_os = "none" paths.
set -eu
cd "$(dirname "$0")/.."
for feature in live-player audio-engine-output-irq; do
    cargo clippy --locked --release --target thumbv7m-none-eabi \
        -p echolab -p echolab-board --lib --bin menu --features "$feature" -- -D warnings
done
