#!/usr/bin/env bash
# Isolated Cortex-M3 experiment. Never deploy these images.
set -euo pipefail
cd "$(dirname "$0")/.."

export RUSTUP_TOOLCHAIN=1.96.0
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
target=thumbv7m-none-eabi
src="$PWD/experiments/signal-overlay"
out="$PWD/target/signal-overlay"
host=$(rustc -vV | sed -n 's/^host: //p')
llvm="$(rustc --print sysroot)/lib/rustlib/$host/bin"
if [[ ! -x "$llvm/llvm-objcopy" ]]; then
    printf '%s\n' 'Install the Rust llvm-tools-preview component for the active toolchain.' >&2
    exit 1
fi
mkdir -p "$out"
rustc --version
export RUSTFLAGS="--remap-path-prefix=$PWD=/opendac -C embed-bitcode=yes"
cargo build --offline --locked -p opendac --lib --release --target "$target" --target-dir "$out/library"
lib="$out/library/$target/release"

if [[ ${1:-} == --build-player ]]; then
    modules=(sustained finite settings eq)
else
    modules=(sustained finite)
fi
for name in "${modules[@]}"; do
    source_dir="$src"
    symbol=signal_family
    audit=--signal
    if [[ $name == settings || $name == eq ]]; then
        source_dir="$PWD/board/playback-overlay"
        symbol=screen_id
        audit=--playback
    fi
    case "$name" in
        sustained|settings) family=1 ;;
        finite|eq) family=2 ;;
    esac
    for suffix in '' .repeat; do
        image="$out/$name$suffix"
        rustc --edition=2024 --target "$target" -C opt-level=s -C panic=abort \
            -C codegen-units=1 -C lto=fat --remap-path-prefix "$PWD=/opendac" \
            --cfg "overlay_$name" -L "dependency=$lib/deps" \
            --extern "opendac=$lib/libopendac.rlib" \
            -C "link-arg=-T$source_dir/module.ld" -C "link-arg=--defsym=$symbol=$family" \
            "$source_dir/module.rs" -o "$image.elf"
        "$llvm/llvm-objcopy" -O binary "$image.elf" "$image.bin"
    done
    cmp "$out/$name.bin" "$out/$name.repeat.bin"
    cmp "$out/$name.elf" "$out/$name.repeat.elf"
    rm "$out/$name.repeat.elf" "$out/$name.repeat.bin"
    node "$src/audit.mjs" "$out/$name.elf" "$out/$name.bin" "$audit"
done

export RUSTFLAGS="--remap-path-prefix=$PWD=/opendac"
if [[ ${1:-} == --build-only || ${1:-} == --build-player ]]; then exit 0; fi
export SIGNAL_OVERLAY_DIR="$out"
cargo test --offline --locked --release --manifest-path "$src/Cargo.toml" \
    --target-dir "$out/host" -- --nocapture
