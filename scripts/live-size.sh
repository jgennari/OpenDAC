#!/bin/sh
# Build and replay the Virtual Nano player offline.
set -eu
case "$#:${1:-}" in
    1:-h|1:--help)
        echo "Usage: $0 --player | --player-build (set ECHOLAB_REFRESH_SIM=0 to skip desktop refresh)" >&2
        exit 0
        ;;
    1:--player|1:--player-build) ;;
    *) echo "Usage: $0 --player | --player-build (set ECHOLAB_REFRESH_SIM=0 to skip desktop refresh)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
root=$(pwd)
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/live-player-verify}"
case "$CARGO_TARGET_DIR" in
    /*) ;;
    *) CARGO_TARGET_DIR="$root/$CARGO_TARGET_DIR" ;;
esac
export CARGO_TARGET_DIR
xtask() {
    cargo run --offline --locked --quiet --target-dir "$root/target" -p echolab-xtask -- "$@"
}

# Optimize the decoder and SD library for throughput while keeping the menu compact.
build_player() {
    ECHOLAB_VIRTUAL_NANO_IRQ=1 CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true \
        RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-Cllvm-args=-inline-threshold=10 -Cllvm-args=-unroll-threshold=12 -Cllvm-args=-enable-machine-outliner=always" \
        cargo rustc --offline --locked --release -p echolab-board --bin menu --features audio-engine-output-irq \
        --target thumbv7m-none-eabi --config 'profile.release.package.echolab.opt-level="z"' \
        --config 'profile.release.package.echolab-board.opt-level="z"' -- \
        -C opt-level=z -C link-arg=--icf=safe
}

if [ "$1" = --player-build ]; then
    build_player
    exit 0
fi

cargo test --offline --locked -p echolab-board --features audio-engine-output-irq \
    --test flac_decode --test mp3_decode --test usb_personalities
cargo test --offline --locked -p echolab-board --lib --features audio-engine-output-irq sd::

build_player

elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
xtask verify-memory "$elf"
xtask keep-firmware menu152-player "$elf"

export NANO_RX="$elf"
cargo test --offline --locked --release -p echolab-sim \
    --test dual_core --test audible --test nano --test nano_endurance --test lifecycle -- \
    --ignored
cargo test --offline --locked --release -p echolab-sim --lib \
    nano::dual_tests::linked_core_b_serves_requests_and_publishes_pcm -- --ignored --exact
cargo test --offline --locked --release -p echolab-sim --test nano_sustained \
    sustained_flac -- --ignored --exact --nocapture

if [ "${ECHOLAB_REFRESH_SIM:-1}" != 0 ]; then
    exec ./scripts/refresh-native-sim.sh
fi
