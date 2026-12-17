#!/bin/sh
# Build and exercise the menu's USB HID and OLED paths in Unicorn.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/live-verify"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
cargo build --locked --release -p echolab-board --bin menu
cargo build --locked --release -p echolab-board --bin menu --target thumbv7m-none-eabi
"${PYTHON:-python3}" -B board/hello/live_verify.py \
    "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" "$CARGO_TARGET_DIR/release/menu"
