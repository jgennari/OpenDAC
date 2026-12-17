#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
root=$(pwd -P)
out="$root/target/player-size"
target=thumbv7m-none-eabi
host=$(rustc -vV | sed -n 's/^host: //p')
llvm="$(rustc --print sysroot)/lib/rustlib/$host/bin"

if [ ! -x "$llvm/llvm-nm" ] || [ ! -x "$llvm/llvm-size" ]; then
    echo 'The active Rust toolchain needs the llvm-tools component.' >&2
    exit 1
fi

mkdir -p "$out"
rustc --version
previous=0
baseline=0
printf '%-9s %8s %8s %10s %8s %10s %10s %10s\n' \
    Stage Image Added 'vs base' BSS 'RAM gap' '16K gap' '32K gap'

measure() {
    stage=$1
    shift
    CARGO_ENCODED_RUSTFLAGS= cargo rustc --quiet --offline --locked \
        --target-dir "$out" --target "$target" \
        -p echolab-board --example player_size --no-default-features --release \
        --config 'profile.release.opt-level="z"' \
        --config 'profile.release.package.echolab.opt-level="z"' \
        --config 'profile.release.lto="fat"' \
        --config 'profile.release.codegen-units=1' \
        --config 'profile.release.panic="abort"' \
        --config 'profile.release.strip="none"' \
        -- -C "link-arg=-T$root/board/examples/player-size.ld" \
        -C "link-arg=-Map=$out/$stage.map" \
        '--check-cfg=cfg(probe_card, probe_fat, probe_library, probe_player)' "$@"
    elf="$out/$stage.elf"
    cp "$out/$target/release/examples/player_size" "$elf"
    "$llvm/llvm-size" -A "$elf" > "$out/$stage.sections"
    "$llvm/llvm-nm" --defined-only --print-size --format=posix "$elf" > "$out/$stage.symbols"

    image_start=$(address __image_start)
    image_end=$(address __image_end)
    ram_start=$(address __ram_start)
    ram_end=$(address __ram_end)
    stack_floor=$(address __stack_floor)
    image=$((image_end - image_start))
    if [ "$stage" = baseline ]; then
        baseline=$image
        previous=$image
    fi
    # Replace the probe's 8 vector bytes with the menu's 1 KiB table.
    # Both align the following text to the same boundary.
    menu_span=$((image - 8 + 1024))
    printf '%-9s %8d %+8d %+10d %8d %10d %10d %10d\n' \
        "$stage" "$image" "$((image - previous))" "$((image - baseline))" \
        "$((ram_end - ram_start))" "$((stack_floor - ram_end))" \
        "$((16 * 1024 - menu_span))" "$((32 * 1024 - menu_span))"
    previous=$image
}

address() {
    hex=$(awk -v symbol="$1" '$1 == symbol { print $3 }' "$out/$stage.symbols")
    if [ -z "$hex" ]; then
        echo "Missing linker symbol $1 in $elf" >&2
        return 1
    fi
    printf '%d\n' "$((0x$hex))"
}

measure baseline
measure card --cfg probe_card
measure fat --cfg probe_card --cfg probe_fat
measure library --cfg probe_card --cfg probe_fat --cfg probe_library
measure player --cfg probe_card --cfg probe_fat --cfg probe_library --cfg probe_player
