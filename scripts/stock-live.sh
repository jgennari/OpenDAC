#!/bin/sh
# Local linked verification only. No slot packaging or USB operations.
set -eu
cd "$(dirname "$0")/.."
slot=${1:-"$(cat target/usb/backup-path)/slot-0.bin"}
export ECHOLAB_STOCK_SLOT="$(cd "$(dirname "$slot")" && pwd)/$(basename "$slot")"
export PYTHON="$(command -v "${PYTHON:-target/board-venv/bin/python}")"
case "$PYTHON" in /*) ;; *) export PYTHON="$PWD/$PYTHON" ;; esac
export PYTHONPATH="$PWD/target/ref${PYTHONPATH:+:$PYTHONPATH}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/live-stock-verify"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
cargo build --offline --locked --release -p echolab-board --bin hello --features rxproof
cargo build --offline --locked --release -p echolab-board --bin menu --features live-stock
cargo build --offline --locked --release -p echolab-board --bin menu --features live-stock \
    --target thumbv7m-none-eabi
set -- "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu" \
    "$CARGO_TARGET_DIR/release/menu" "$CARGO_TARGET_DIR/release/hello"
"$PYTHON" -B board/research/stock_link_verify.py "$ECHOLAB_STOCK_SLOT" "$1"
"$PYTHON" -B board/hello/stock_failure_verify.py "$@"
"$PYTHON" -B board/hello/live_rx_verify.py --stream "$@"
"$PYTHON" -B board/hello/live_sustain_verify.py --stock --gain "$@"
