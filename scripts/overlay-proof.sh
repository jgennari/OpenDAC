#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
export CARGO_TARGET_DIR="$PWD/target/overlay-proof/host"
proof="$PWD/experiments/overlay"
output="$PWD/target/overlay-proof"
host=$(rustc -vV | sed -n 's/^host: //p')
objcopy="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-objcopy"
if [[ ! -x "$objcopy" ]]; then
    printf '%s\n' 'This proof requires the Rust llvm-tools-preview component.' >&2
    exit 1
fi
mkdir -p "$output"

build() {
    local name=$1 source=$2 layout=$3
    rustc --edition=2024 --target thumbv7m-none-eabi \
        -C opt-level=s -C panic=abort -C codegen-units=1 \
        -C "link-arg=-T$proof/$layout" \
        "$proof/$source" -o "$output/$name.elf"
    "$objcopy" -O binary "$output/$name.elf" "$output/$name.bin"
    printf '%s  %s bytes\n' "$name.bin" "$(wc -c < "$output/$name.bin" | tr -d ' ')"
}

build overlay-a module-a.rs overlay.ld
build overlay-b module-b.rs overlay.ld
build resident resident.rs resident.ld

cargo test --offline --locked --manifest-path "$proof/Cargo.toml" -- --nocapture
