#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
features=
case "${1:-}" in
    --pcm|--snapshot|--ack|--wake|--dacid|--dacstate|--dacmute|--loadtone|--txproof|--rxproof)
        features=${1#--}
        export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$features"
        export CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true ;;
esac
expected=$(cargo run --locked --quiet --release -p echolab-board --bin hello --features "$features")
cargo build --locked --release -p echolab-board --bin hello --features "$features" --target thumbv7m-none-eabi
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/hello"
case "$features" in
    ack|wake|dacid|dacstate|dacmute|loadtone|txproof|rxproof)
        set -- "--$features" "$CARGO_TARGET_DIR/release/hello" ;;
esac
"${PYTHON:-python3}" -B board/hello/verify.py "$elf" "$expected" "$@"
