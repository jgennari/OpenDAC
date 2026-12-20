#!/bin/sh
# Host linting misses target_os = "none" and the optional ADC diagnostic.
set -eu
cd "$(dirname "$0")/.."
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab -p echolab-board --lib --bins -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin menu --no-default-features --features rocker,legacy-menu -- -D warnings
cargo clippy --locked --release --target thumbv7m-none-eabi \
    -p echolab-board --bin menu --features probe -- -D warnings
for feature in live-rx live-stream live-menu live-flac live-player live-native live-native-full \
    live-64 live-buffer64 live-matrix64 live-edit64 live-dma64; do
    cargo clippy --locked --release --target thumbv7m-none-eabi \
        -p echolab-board --bin menu --features "$feature" -- -D warnings
done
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
