#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS=2
export CARGO_TARGET_DIR="$PWD/target/peq-thumb"
probe=scripts/tests/peq-thumb
target=thumbv7m-none-eabi
host=$(rustc -vV | sed -n 's/^host: //p')
objcopy="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-objcopy"
RUSTFLAGS="-C link-arg=-Tlayout.ld" \
    cargo build --offline --locked --release --target "$target" --manifest-path "$probe/Cargo.toml"
"$objcopy" -O binary "$CARGO_TARGET_DIR/$target/release/peq-measure" "$CARGO_TARGET_DIR/arm.bin"
cargo run --offline --locked --release --manifest-path "$probe/Cargo.toml" -- "$CARGO_TARGET_DIR/arm.bin"
