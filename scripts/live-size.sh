#!/bin/sh
# Validate the 64 KiB variants without opening USB.
set -eu
cd "$(dirname "$0")/.."
case "$#:${1:-}" in
    0:) feature=live-64 ;;
    1:--dma) feature=live-dma64 ;;
    1:--menu) feature=live-menu; set -- --menu ;;
    1:--edit) feature=live-edit64; set -- --buffer ;;
    1:--matrix) feature=live-matrix64; set -- --buffer ;;
    1:--buffer) feature=live-buffer64 ;;
    *) echo 'usage: scripts/live-size.sh [--menu|--buffer|--matrix|--edit|--dma]' >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$feature-verify"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true
if [ "${1:-}" = --buffer ]; then export CARGO_PROFILE_RELEASE_OPT_LEVEL=3; fi
py=${PYTHON:-target/board-venv/bin/python}
cargo build --offline --locked --release -p echolab-board --bin hello --features rxproof
cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature"
if [ "$feature" = live-menu ]; then
    # Apply the RX64 Home size setting to the shared crate's package override too.
    cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" \
        --target thumbv7m-none-eabi --config 'profile.release.package.echolab.opt-level="z"'
else
    cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" \
        --target thumbv7m-none-eabi
fi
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
    "$py" -B board/hello/live_sd_verify.py "$elf"
    "$py" -B board/hello/live_wav_verify.py "$elf"
    "$py" -B board/hello/live_queue_verify.py "$elf"
    "$py" -B board/hello/live_tools_verify.py "$elf"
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
