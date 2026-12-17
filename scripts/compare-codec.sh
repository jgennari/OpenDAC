#!/bin/sh
# Offline only. The Rust recorder builds without a stock input.
set -eu
cd "$(dirname "$0")/.."
build=${CARGO_TARGET_DIR:-target}/codec-compare
cargo build --offline --locked -p echolab-board --example codec_trace --target-dir "$build"
slot=${ECHOLAB_STOCK_SLOT:-"$(cat target/usb/backup-path)/slot-0.bin"}
export PYTHONPATH="$PWD/target/ref${PYTHONPATH:+:$PYTHONPATH}"
"${PYTHON:-target/board-venv/bin/python}" -B board/research/compare_codec.py \
    "$slot" "$build/debug/examples/codec_trace" "$build/trace.jsonl" "$@"
