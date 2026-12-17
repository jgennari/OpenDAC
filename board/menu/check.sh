#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
target=${CARGO_TARGET_DIR:-target}
export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
case "${1:-}" in
    "")
        cargo build --offline --locked --release -p echolab-board --bin menu --target thumbv7m-none-eabi
        exit 0 ;;
    --legacy)
        features=legacy-menu
        target="$target/menu-legacy"
        shift ;;
    --rocker)
        features=rocker,legacy-menu
        target="$target/rocker" ;;
    --probe)
        features=probe
        target="$target/probe" ;;
    *) exit 2 ;;
esac
export CARGO_TARGET_DIR="$target"
cargo build --offline --locked --release -p echolab-board --bin menu --no-default-features --features "$features"
cargo build --offline --locked --release -p echolab-board --bin menu --no-default-features --features "$features" --target thumbv7m-none-eabi
"${PYTHON:-python3}" -B board/menu/verify.py \
    "$target/thumbv7m-none-eabi/release/menu" "$target/release/menu" "$@"
