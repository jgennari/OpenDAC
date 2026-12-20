#!/bin/sh
# Host tests for the DAC queue sizing model.
set -eu
cd "$(dirname "$0")/.."
out=${CARGO_TARGET_DIR:-target}/dac-size
mkdir -p "$out"
rustc --edition 2024 --test board/research/dac_size.rs -o "$out/tests"
"$out/tests"
