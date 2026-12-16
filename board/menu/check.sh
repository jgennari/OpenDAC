#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
cargo build --offline --locked --release -p echolab-board --bin menu
cargo build --offline --locked --release -p echolab-board --bin menu --target thumbv7m-none-eabi
target=${CARGO_TARGET_DIR:-target}
"${PYTHON:-python3}" -B board/menu/verify.py \
    "$target/thumbv7m-none-eabi/release/menu" "$target/release/menu" "$@"
