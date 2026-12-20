#!/bin/sh
# Build or check the 152 KiB native player using only local files.
set -eu
usage="Usage: $0 [build|check] [--full|--engine|--engine-irq|--engine-output-irq]"
case "$#:${1:-}:${2:-}" in
    0::|1:build:|1:check:|2:build:--full|2:check:--full|2:build:--engine|2:check:--engine|2:build:--engine-irq|2:check:--engine-irq|2:build:--engine-output-irq|2:check:--engine-output-irq) ;;
    1:-h:|1:--help:) echo "$usage"; exit 0 ;;
    *) echo "$usage" >&2; exit 2 ;;
esac
action=${1:-build}

cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/launch/build-recipe}"
profile=menu152-player
target=thumbv7m-none-eabi
output="$CARGO_TARGET_DIR/package"
feature=live-native
case "${2:-}" in
    --full)
        feature=live-native-full
        output="$CARGO_TARGET_DIR/package-full"
        ;;
    --engine)
        feature=audio-engine
        output="$CARGO_TARGET_DIR/package-engine"
        ;;
    --engine-output-irq)
        feature=audio-engine-output-irq
        output="$CARGO_TARGET_DIR/package-output-irq"
        ;;
    --engine-irq)
        feature=audio-engine-irq
        output="$CARGO_TARGET_DIR/package-irq"
        ;;
esac
python=${PYTHON:-target/board-venv/bin/python}
package_elf="$output/$profile.elf"
candidate="$output/$profile.candidate"

set -- target/ref/NANO_*.img.raw
if [ ! -f "$1" ]; then
    echo "Missing saved NandBoot2 reference files in target/ref/" >&2
    exit 1
fi
"$python" -B -c 'import elftools; import unicorn'
"$python" -B board/image/nano.py reference

build_menu() {
    CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=true ECHOLAB_NATIVE_RX_KIB=152 \
        cargo rustc --offline --locked --release -p echolab-board --bin menu \
        --features "$feature" --target "$target" \
        --config 'profile.release.package.echolab.opt-level="z"' \
        --config 'profile.release.package.echolab-board.opt-level=3' -- -C opt-level=z "$@"
}

elf="$package_elf"
if [ "$action" = build ]; then
    case "$feature" in
        audio-engine-irq|audio-engine-output-irq)
            RUSTFLAGS='-Cllvm-args=-inline-threshold=10 -Cllvm-args=-unroll-threshold=12 -Cllvm-args=-enable-machine-outliner=always' \
                build_menu -C link-arg=--icf=safe
            ;;
        live-native)
            build_menu
            ;;
        *)
            RUSTFLAGS='-Cllvm-args=-inline-threshold=15 -Cllvm-args=-unroll-threshold=20 -Cllvm-args=-enable-machine-outliner=always' \
                build_menu -C link-arg=--icf=safe
            ;;
    esac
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
