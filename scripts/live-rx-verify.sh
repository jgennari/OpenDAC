#!/bin/sh
# Build and verify the live menu's one-shot RX proof and USB handoff offline.
set -eu
cd "$(dirname "$0")/.."
feature=live-rx
case "$#:${1:-}" in
    1:--rail) feature=live-rail; set -- --stream ;;
    1:--amp) feature=live-amp; set -- --stream ;;
    1:--tone) feature=live-tone; set -- --stream ;;
    1:--menu) exec ./scripts/live-size.sh --menu ;;
    1:--stage) feature=live-stage; set -- --stream ;;
    1:--observe) feature=live-observe; set -- --stream ;;
    1:--gain) feature=live-gain; set -- --stream ;;
    1:--sustain) feature=live-sustain; set -- --stream ;;
    1:--stream) feature=live-stream ;;
    0:) ;;
    *) echo "Usage: $0 [--stream|--sustain|--gain|--observe|--stage|--rail|--amp|--tone|--menu]" >&2; exit 2 ;;
esac

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$feature-verify"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
cargo build --offline --locked --release -p echolab-board --bin hello --features rxproof
cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature"
# Fit the gain, stage, rail and amplifier diagnostics in their 32 KiB slot.
thumb_menu() {
    cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" \
        --target thumbv7m-none-eabi "$@"
}
case "$feature" in
    live-gain) thumb_menu --config 'profile.release.package.echolab.opt-level="z"' ;;
    live-stage|live-rail|live-amp) CARGO_PROFILE_RELEASE_OPT_LEVEL=z thumb_menu --config 'profile.release.package.echolab.opt-level="z"' ;;
    *) thumb_menu ;;
esac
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
