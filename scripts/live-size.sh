#!/bin/sh
# Validate the 64 KiB variants without opening USB.
set -eu
cd "$(dirname "$0")/.."
case "$#:${1:-}" in
    0:) feature=live-64 ;;
    1:--dma) feature=live-dma64 ;;
    1:--bench|1:--menu) feature=live-menu; set -- --bench ;;
    1:--edit) feature=live-edit64; set -- --buffer ;;
    1:--matrix) feature=live-matrix64; set -- --buffer ;;
    1:--buffer) feature=live-buffer64 ;;
    *) echo 'usage: scripts/live-size.sh [--menu|--bench|--buffer|--matrix|--edit|--dma]' >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$feature-verify"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true
if [ "${1:-}" = --buffer ]; then export CARGO_PROFILE_RELEASE_OPT_LEVEL=3; fi
py=${PYTHON:-target/board-venv/bin/python}
cargo build --offline --locked --release -p echolab-board --bin hello --features rxproof
cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature"
cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" --target thumbv7m-none-eabi
elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
host="$CARGO_TARGET_DIR/release"
if [ "$feature" = live-dma64 ]; then
    "$py" -B board/hello/live_dma_verify.py "$elf" "$host/menu"
else
    "$py" -B board/hello/live_size_verify.py "$@" "$elf" "$host/menu" "$host/hello"
fi
for raw in target/ref/NANO_*.img.raw; do
    [ -f "$raw" ] || continue
    "$py" -B board/image/loader_check.py "$raw" "$elf" --profile menu64
done
if [ "$feature" = live-menu ]; then
    cargo build --offline --locked -p echolab-sim --example bench_fixture
    "$py" -B board/hello/live_bench_verify.py --menu64 "$elf" "$host/hello" "$CARGO_TARGET_DIR/debug/examples/bench_fixture"
fi
if [ "$feature" = live-buffer64 ]; then
    "$py" -B board/hello/live_buffer_verify.py "$elf" "$host/hello"
fi
if [ "$feature" = live-matrix64 ]; then
    cargo build --offline --locked -p echolab-board --example matrix_pcm
    "$py" -B board/hello/live_buffer_verify.py --matrix "$CARGO_TARGET_DIR/debug/examples/matrix_pcm" "$elf" "$host/hello"
fi
if [ "$feature" = live-edit64 ]; then
    cargo build --offline --locked -p echolab-board --example edit_pcm
    "$py" -B board/hello/live_edit_verify.py "$elf" "$host/hello" "$CARGO_TARGET_DIR/debug/examples/edit_pcm"
fi
