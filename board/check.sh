#!/bin/sh
# Build both sides of the comparison. Only the host program runs natively.
set -eu
cd "$(dirname "$0")/.."
cargo test --locked -p echolab-board --lib
expected=$(cargo run --locked --quiet --release -p echolab-board --bin offline)
cargo build --locked --release -p echolab-board --bin offline --target thumbv7m-none-eabi
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/offline"
"${PYTHON:-python3}" board/verify.py "$elf" "$expected"

# This second proof needs a separate synthetic stack. Never package it as a slot.
expected=$(cargo run --locked --quiet --release -p echolab-board --bin card)
cargo build --locked --release -p echolab-board --bin card --target thumbv7m-none-eabi
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/card"
"${PYTHON:-python3}" board/verify.py --card "$elf" "$expected"
