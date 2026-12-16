#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
features=
if [ "${1:-}" = --pcm ] || [ "${1:-}" = --snapshot ] || [ "${1:-}" = --ack ] || [ "${1:-}" = --wake ] || [ "${1:-}" = --dacid ] || [ "${1:-}" = --dacstate ] || [ "${1:-}" = --dacmute ] || [ "${1:-}" = --loadtone ]; then
    features=${1#--}
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$features"
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true
fi
expected=$(cargo run --locked --quiet --release -p echolab-board --bin hello --features "$features")
cargo build --locked --release -p echolab-board --bin hello --features "$features" --target thumbv7m-none-eabi
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/hello"
if [ "$features" = ack ] || [ "$features" = wake ] || [ "$features" = dacid ] || [ "$features" = dacstate ] || [ "$features" = dacmute ] || [ "$features" = loadtone ]; then
    set -- "--$features" "$CARGO_TARGET_DIR/release/hello"
fi
"${PYTHON:-python3}" -B board/hello/verify.py "$elf" "$expected" "$@"
