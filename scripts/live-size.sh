#!/bin/sh
# Build and replay the Virtual Nano player offline.
set -eu
case "$#:${1:-}" in
    1:--player) ;;
    *) echo "Usage: $0 --player (set ECHOLAB_REFRESH_SIM=0 to skip desktop refresh)" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/live-player-verify}"
py=${PYTHON:-target/board-venv/bin/python}

cargo test --offline --locked -p echolab-board --features live-player \
    --test flac_decode --test mp3_decode --test usb_personalities
cargo test --offline --locked -p echolab-board --lib --features live-player sd::

# Optimize the decoder and SD library for throughput while keeping the menu compact.
CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true \
    cargo rustc --offline --locked --release -p echolab-board --bin menu --features live-player \
    --target thumbv7m-none-eabi --config 'profile.release.package.echolab.opt-level="z"' \
    --config 'profile.release.package.echolab-board.opt-level=3' -- -C opt-level=s

elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
"$py" -B scripts/virtual_player.py "$elf"

if [ "${ECHOLAB_REFRESH_SIM:-1}" != 0 ]; then
    exec ./scripts/refresh-native-sim.sh
fi
