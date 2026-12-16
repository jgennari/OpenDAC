#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
expected=$(cargo run --locked --quiet --release -p echolab-board --bin hello)
cargo build --locked --release -p echolab-board --bin hello --target thumbv7m-none-eabi
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/hello"
"${PYTHON:-python3}" -B board/hello/verify.py "$elf" "$expected" "$@"
