#!/bin/sh
# Synthetic links only. No access to USB, a card or the board.
set -eu
cd "$(dirname "$0")/.."
out=target/dac-size
mkdir -p "$out"
src=board/research/dac_size.rs
rustc --edition 2024 --test "$src" -o "$out/tests"
"$out/tests"
host=$(rustc -vV | sed -n 's/^host: //p')
size="$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-size"
for stage in baseline queue; do
    rustc --edition 2024 --target thumbv7m-none-eabi -C opt-level=z -C lto=fat \
        -C panic=abort -C link-arg=-Tboard/examples/player-size.ld -A dead_code \
        --cfg "$stage" "$src" -o "$out/$stage.elf"
done
"$size" "$out/baseline.elf" "$out/queue.elf"
