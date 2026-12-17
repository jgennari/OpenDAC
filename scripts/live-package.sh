#!/bin/sh
# Build, emulate and package the live-stream menu using local files.
set -eu
case "$#:${1:-}" in
    0:) feature=stream ;;
    1:--rail) feature=rail ;;
    1:--amp) feature=amp ;;
    1:--tone) feature=tone ;;
    1:--bench) feature=bench ;;
    1:--stage) feature=stage ;;
    1:--observe) feature=observe ;;
    1:--gain) feature=gain ;;
    1:--sustain) feature=sustain ;;
    *) echo "Usage: $0 [--sustain|--gain|--observe|--stage|--rail|--amp|--tone|--bench]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."

export PYTHON="${PYTHON:-target/board-venv/bin/python}"
build_root=${CARGO_TARGET_DIR:-target}
mkdir -p -- "$build_root"
build=$(mktemp -d -- "$build_root/live-package.XXXXXXXX")
trap 'rm -rf -- "$build"' EXIT
trap 'exit 1' HUP INT TERM

CARGO_TARGET_DIR="$build" ./scripts/live-rx-verify.sh "--$feature"
"$PYTHON" -B scripts/live_package.py \
    "$build/live-$feature-verify/thumbv7m-none-eabi/release/menu"
