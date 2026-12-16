#!/bin/sh
# Host linting misses target_os = "none" and the optional ADC diagnostic.
set -eu
cd "$(dirname "$0")/.."
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab -p echolab-board --lib --bins -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin menu --features rocker -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin menu --features probe -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features pcm -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features snapshot -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features ack -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features wake -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features dacid -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features dacstate -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features dacmute -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features loadtone -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features txproof -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin hello --features rxproof -- -D warnings
