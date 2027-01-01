#!/bin/sh
# Run the host checks from any directory.
set -eu
cd "$(dirname "$0")/.."
./scripts/check-cleanup.sh
node --test scripts/tests/rockusb.test.mjs scripts/tests/slots.test.mjs scripts/qualify*.test.mjs scripts/player-rustc.test.mjs
cargo fmt --all -- --check
cargo clippy --offline --locked --workspace --all-targets -- -D warnings
cargo clippy --offline --locked -p opendac-board --all-targets --features audio-engine-output-irq -- -D warnings
cargo test --offline --locked --workspace
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq
cargo test --offline --locked -p opendac-board --features player \
    --test flac_decode --test mp3_decode --test usb_personalities --test usb_file
cargo test --offline --locked -p opendac-board --lib --features player sd::
cargo test --offline --locked -p opendac-board --example codec_trace
cargo run --offline --locked --quiet -p opendac-sim -- --help
./scripts/dac-size.sh
