#!/bin/sh
# Build the hardware player, with local Loader verification for packaging.
set -eu
usage="Usage: $0 ci | [build|check] [--engine-output-irq]"
case "$#:${1:-}:${2:-}" in
    0::|1:ci:|1:build:|1:check:|2:build:--engine-output-irq|2:check:--engine-output-irq) ;;
    1:-h:|1:--help:) echo "$usage"; exit 0 ;;
    *) echo "$usage" >&2; exit 2 ;;
esac
action=${1:-build}

cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/launch/build-recipe}"
target=thumbv7m-none-eabi

build_menu() {
    CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true \
        RUSTFLAGS='-Cllvm-args=-inline-threshold=10 -Cllvm-args=-unroll-threshold=12 -Cllvm-args=-enable-machine-outliner=always' \
        cargo rustc --offline --locked --release -p echolab-board --bin menu \
        --features audio-engine-output-irq --target "$target" \
        --config 'profile.release.package.echolab.opt-level="z"' \
        --config 'profile.release.package.echolab-board.opt-level=3' -- \
        -C opt-level=z -C link-arg=--icf=safe
}

if [ "$action" = ci ]; then
    build_menu
    exit
fi

profile=menu192-native
output="$CARGO_TARGET_DIR/package-output-irq"
python=${PYTHON:-target/board-venv/bin/python}
package_elf="$output/opendac-native.elf"
candidate="$output/opendac-native.candidate"
if [ "$action" = check ] && [ ! -e "$package_elf" ] && [ ! -e "$candidate" ]; then
    package_elf="$output/$profile.elf"
    candidate="$output/$profile.candidate"
fi

set -- target/ref/NANO_*.img.raw
if [ ! -f "$1" ]; then
    echo "Missing saved NandBoot2 reference files in target/ref/" >&2
    exit 1
fi
"$python" -B -c 'import elftools; import unicorn'
"$python" -B board/image/nano.py reference

elf="$package_elf"
if [ "$action" = build ]; then
    build_menu
    elf="$CARGO_TARGET_DIR/$target/release/menu"
fi

"$python" -B scripts/verify-player-memory.py "$elf" --profile "$profile"
for raw in "$@"; do
    "$python" -B board/image/loader_check.py "$raw" "$elf" --profile "$profile" --reference
done
if [ "$action" = build ]; then
    "$python" -B scripts/live_package.py "$elf" --profile "$profile" --output-dir "$output"
fi
"$python" -B board/image/nano.py verify "$candidate" "$package_elf" --profile "$profile"
