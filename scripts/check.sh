#!/bin/sh
# Run the host checks from any directory.
set -eu
cd "$(dirname "$0")/.."
./scripts/check-cleanup.sh
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo clippy --offline --locked -p echolab-board --all-targets --features audio-engine-output-irq -- -D warnings
cargo test --offline --locked --workspace
cargo test --offline --locked -p echolab-board --features audio-engine-output-irq
cargo test --offline --locked -p echolab-board --features live-player \
    --test flac_decode --test mp3_decode --test usb_personalities
cargo test --offline --locked -p echolab-board --lib --features live-player sd::
cargo test --offline --locked -p echolab-board --example codec_trace
cargo run --offline --locked --quiet -p echolab-sim -- --help
./scripts/dac-size.sh
