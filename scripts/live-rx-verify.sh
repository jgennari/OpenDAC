#!/bin/sh
# Build and verify the live menu's one-shot RX proof and USB handoff offline.
set -eu
cd "$(dirname "$0")/.."
feature=live-rx
case "$#:${1:-}" in
    1:--rail) feature=live-rail; set -- --stream ;;
    1:--amp) feature=live-amp; set -- --stream ;;
    1:--tone) feature=live-tone; set -- --stream ;;
    1:--bench) feature=live-bench; set -- --stream ;;
    1:--stage) feature=live-stage; set -- --stream ;;
    1:--observe) feature=live-observe; set -- --stream ;;
    1:--gain) feature=live-gain; set -- --stream ;;
    1:--sustain) feature=live-sustain; set -- --stream ;;
    1:--stream) feature=live-stream ;;
    0:) ;;
    *) echo "Usage: $0 [--stream|--sustain|--gain|--observe|--stage|--rail|--amp|--tone|--bench]" >&2; exit 2 ;;
esac

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$feature-verify"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
if [ "$feature" = live-bench ]; then export CARGO_PROFILE_RELEASE_OPT_LEVEL=z; fi
cargo build --offline --locked --release -p echolab-board --bin hello --features rxproof
cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature"
cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" \
    --target thumbv7m-none-eabi
if [ "$feature" = live-bench ]; then
    cargo build --offline --locked -p echolab-sim --example bench_fixture
    exec "${PYTHON:-target/board-venv/bin/python}" -B board/hello/live_bench_verify.py \
        "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" "$CARGO_TARGET_DIR/release/hello" \
        "$CARGO_TARGET_DIR/debug/examples/bench_fixture"
fi
"${PYTHON:-target/board-venv/bin/python}" -B board/hello/live_rx_verify.py "$@" \
    "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" "$CARGO_TARGET_DIR/release/menu" \
    "$CARGO_TARGET_DIR/release/hello"
if [ "$feature" = live-rail ] || [ "$feature" = live-stage ] || [ "$feature" = live-observe ] || [ "$feature" = live-sustain ] || [ "$feature" = live-gain ]; then
    set --
    if [ "$feature" = live-rail ] || [ "$feature" = live-stage ]; then set -- --gain --observe --stage; fi
    if [ "$feature" = live-observe ]; then set -- --gain --observe; fi
    if [ "$feature" = live-gain ]; then set -- --gain; fi
    "${PYTHON:-target/board-venv/bin/python}" -B board/hello/live_sustain_verify.py "$@" \
        "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" "$CARGO_TARGET_DIR/release/menu" \
        "$CARGO_TARGET_DIR/release/hello"
fi
if [ "$feature" = live-rail ]; then
    "${PYTHON:-target/board-venv/bin/python}" -B board/hello/live_rail_verify.py \
        "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" "$CARGO_TARGET_DIR/release/menu" \
        "$CARGO_TARGET_DIR/release/hello"
fi
if [ "$feature" = live-amp ] || [ "$feature" = live-tone ]; then
    set --
    if [ "$feature" = live-tone ]; then set -- --tone; fi
    "${PYTHON:-target/board-venv/bin/python}" -B board/hello/live_amp_verify.py "$@" \
        "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" "$CARGO_TARGET_DIR/release/menu" \
        "$CARGO_TARGET_DIR/release/hello"
fi
