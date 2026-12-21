#!/bin/sh
# Keep the desktop release outside the firmware build directory.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="$PWD/target"
unset CARGO_BUILD_TARGET CARGO_PROFILE_RELEASE_OPT_LEVEL CARGO_PROFILE_RELEASE_LTO
if [ "$(uname -s)" = Darwin ]; then
    exec ./scripts/mac-app.sh --offline
fi
exec cargo build --offline --locked --release -p opendac-sim
