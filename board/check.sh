#!/bin/sh
# Build both sides of the comparison. Only the host program runs natively.
set -eu
cd "$(dirname "$0")/.."
cargo test --locked -p echolab-board --lib
expected=$(cargo run --locked --quiet --release -p echolab-board --bin offline)
CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true \
    cargo build --locked --release -p echolab-board --bin offline --target thumbv7m-none-eabi \
        --config 'profile.release.package.echolab.opt-level="z"'
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/offline"
"${PYTHON:-python3}" board/verify.py "$elf" "$expected"

# Exercise the compact Thumb build with the same stack budget as the menu.
expected=$(cargo run --locked --quiet --release -p echolab-board --bin card)
CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true \
    cargo build --locked --release -p echolab-board --bin card --target thumbv7m-none-eabi
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/card"
"${PYTHON:-python3}" board/verify.py --card "$elf" "$expected"
