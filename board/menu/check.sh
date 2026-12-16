#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
target=${CARGO_TARGET_DIR:-target}
features=
if [ "${1:-}" = --rocker ] || [ "${1:-}" = --probe ]; then
    # Keep this ELF and the matching native renderer separate from the bench menu.
    features=${1#--}
    target="$target/$features"
    export CARGO_TARGET_DIR="$target"
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
fi
cargo build --offline --locked --release -p echolab-board --bin menu --features "$features"
cargo build --offline --locked --release -p echolab-board --bin menu --features "$features" --target thumbv7m-none-eabi
"${PYTHON:-python3}" -B board/menu/verify.py \
    "$target/thumbv7m-none-eabi/release/menu" "$target/release/menu" "$@"
