#!/usr/bin/env bash
# Virtual Nano only. Never pass these fixtures to an installer.
set -euo pipefail
cd "$(dirname "$0")/.."
export OVERLAY_DIR="$PWD/target/overlay-proof"
export OVERLAY_BASE="${1:-$PWD/target/dist/firmware/player.bin}"
OVERLAY_BASE=$(realpath "$OVERLAY_BASE")
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
./scripts/overlay-proof.sh

target=thumbv7m-none-eabi
out="$OVERLAY_DIR/board"
RUSTFLAGS="--cfg opendac_experimental_app_slot" cargo build --offline --locked \
    --release -p opendac-board --lib --target "$target" --target-dir "$out"
lib="$out/$target/release"
RUSTFLAGS="--cfg opendac_experimental_app_slot" cargo build --offline --locked --release -p opendac --lib --target "$target" --target-dir "$out"
host=$(rustc -vV | sed -n 's/^host: //p')
objcopy="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-objcopy"
rustc --edition=2024 --target "$target" -C opt-level=s -C panic=abort \
    -L "dependency=$lib/deps" --extern "opendac=$lib/libopendac.rlib" \
    -C "link-arg=-T$PWD/experiments/overlay/overlay.ld" \
    experiments/slot-overlay/tone.rs -o "$OVERLAY_DIR/overlay-tone.elf"
"$objcopy" -O binary "$OVERLAY_DIR/overlay-tone.elf" "$OVERLAY_DIR/overlay-tone.bin"
./scripts/signal-overlay.sh
node experiments/slot-overlay/pack.mjs
build_kernel() {
    local name=$1
    shift
    rustc --edition=2024 --target "$target" -C opt-level=s -C panic=abort "$@" \
        -L "dependency=$lib/deps" --extern "opendac_board=$lib/libopendac_board.rlib" \
        -C "link-arg=-T$PWD/experiments/slot-overlay/kernel.ld" \
        experiments/slot-overlay/kernel.rs -o "$OVERLAY_DIR/$name.elf"
    "$objcopy" -O binary "$OVERLAY_DIR/$name.elf" "$OVERLAY_DIR/$name.bin"
}
build_kernel probe --cfg storage_probe
build_kernel signals --cfg signal_storage --extern "opendac=$lib/libopendac.rlib"
build_kernel kernel
cargo test --offline --locked -p opendac-sim --lib nano::slot_overlay:: \
    -- --ignored --nocapture
