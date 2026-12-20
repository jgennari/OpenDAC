#!/bin/sh
# Validate the linked firmware and replay it without opening USB.
set -eu
cd "$(dirname "$0")/.."
case "$#:${1:-}" in
    0:) feature=live-64 ;;
    1:--dma) feature=live-dma64 ;;
    1:--menu) feature=live-menu; set -- --menu ;;
    1:--flac) feature=live-flac ;;
    1:--player) feature=live-player ;;
    1:--edit) feature=live-edit64; set -- --buffer ;;
    1:--matrix) feature=live-matrix64; set -- --buffer ;;
    1:--buffer) feature=live-buffer64 ;;
    *) echo 'usage: scripts/live-size.sh [--menu|--flac|--player|--buffer|--matrix|--edit|--dma]' >&2; exit 2 ;;
esac
if [ "$feature" = live-player ]; then
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/live-player-verify}"
else
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/$feature-verify"
fi
opt_level=z
if [ "${1:-}" = --buffer ]; then opt_level=3; fi
firmware_cargo() {
    CARGO_PROFILE_RELEASE_OPT_LEVEL="$opt_level" CARGO_PROFILE_RELEASE_LTO=true cargo "$@"
}
py=${PYTHON:-target/board-venv/bin/python}
if [ "$feature" = live-flac ] || [ "$feature" = live-player ]; then
    profile=menu96-flac
    if [ "$feature" = live-player ]; then profile=menu152-player; fi
    firmware_cargo test --offline --locked -p echolab-board --test flac_decode --features "$feature"
    if [ "$feature" = live-player ]; then
        firmware_cargo test --offline --locked -p echolab-board --test mp3_decode --features "$feature"
        firmware_cargo test --offline --locked -p echolab-board --test usb_personalities --features "$feature"
    fi
    firmware_cargo test --offline --locked -p echolab-board --lib --features "$feature" sd::
    opt_level=s
    # Optimize the decoder and SD library for throughput while keeping the menu compact.
    firmware_cargo rustc --offline --locked --release -p echolab-board --bin menu --features "$feature" \
        --target thumbv7m-none-eabi --config 'profile.release.package.echolab.opt-level="z"' \
        --config 'profile.release.package.echolab-board.opt-level=3' -- -C opt-level=s
    elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
    if [ "$feature" = live-player ]; then
        "$py" -B scripts/verify-player-memory.py "$elf"
    fi
    "$py" -B board/hello/live_flac_verify.py "$elf" --profile "$profile"
    "$py" -B board/hello/live_wav_verify.py "$elf" --profile "$profile"
    "$py" -B board/hello/live_flac_verify.py "$elf" --profile "$profile" --cadence --cd --sd-us 1100
    if [ "$feature" = live-player ]; then
        "$py" -B board/hello/live_flac_verify.py "$elf" --profile "$profile" --cadence --cd --sd-us 2100
        # The original 152 KiB player starved its software queue in this replay.
        "$py" -B board/hello/live_flac_verify.py "$elf" --profile "$profile" --cadence --cd --sd-us 3200
    fi
    "$py" -B board/hello/live_flac_verify.py "$elf" --profile "$profile" --cadence --stop-during-decode --sd-us 3150
    if [ "$feature" = live-player ]; then
        "$py" -B board/hello/live_stop_verify.py "$elf" --tracks 32
        "$py" -B board/hello/live_mp3_verify.py "$elf"
        "$py" -B board/hello/live_usb_modes_verify.py "$elf"
    fi
    for raw in target/ref/NANO_*.img.raw; do
        [ -f "$raw" ] || continue
        "$py" -B board/image/loader_check.py "$raw" "$elf" --profile "$profile"
    done
    "$py" -B scripts/keep-firmware.py "$profile" "$elf"
    exec ./scripts/refresh-native-sim.sh
fi
firmware_cargo build --offline --locked --release -p echolab-board --bin hello --features rxproof
firmware_cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature"
case "$feature" in
    live-buffer64|live-matrix64|live-edit64)
        # Fit the Thumb menu below the reserved high page while keeping host builds at -O3.
        opt_level=s firmware_cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" \
            --target thumbv7m-none-eabi --config 'profile.release.package.echolab.opt-level="z"'
        ;;
    live-menu)
        # Keep the production Thumb menu below the reserved RX64 high page.
        firmware_cargo rustc --offline --locked --release -p echolab-board --bin menu --features "$feature" \
            --target thumbv7m-none-eabi --config 'profile.release.package.echolab.opt-level="z"' -- \
            -C llvm-args=-inline-threshold=10 -C llvm-args=-unroll-threshold=12 \
            -C llvm-args=-enable-machine-outliner=always -C link-arg=--icf=safe
        ;;
    *)
        firmware_cargo build --offline --locked --release -p echolab-board --bin menu --features "$feature" \
            --target thumbv7m-none-eabi
        ;;
esac
elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
host="$CARGO_TARGET_DIR/release"
if [ "$feature" = live-dma64 ]; then
    "$py" -B board/hello/live_dma_verify.py "$elf" "$host/menu"
else
    "$py" -B board/hello/live_size_verify.py "$@" "$elf" "$host/menu" "$host/hello"
fi
for raw in target/ref/NANO_*.img.raw; do
    [ -f "$raw" ] || continue
    "$py" -B board/image/loader_check.py "$raw" "$elf" --profile menu64
done
if [ "$feature" = live-menu ]; then
    "$py" -B board/hello/live_sd_verify.py "$elf"
    "$py" -B board/hello/live_wav_verify.py "$elf"
    "$py" -B board/hello/live_queue_verify.py "$elf"
    "$py" -B board/hello/live_tools_verify.py "$elf"
    "$py" -B scripts/keep-firmware.py menu64 "$elf"
    exec ./scripts/refresh-native-sim.sh
fi
if [ "$feature" = live-buffer64 ]; then
    "$py" -B board/hello/live_buffer_verify.py "$elf" "$host/hello"
fi
if [ "$feature" = live-matrix64 ]; then
    firmware_cargo build --offline --locked -p echolab-board --example matrix_pcm
    "$py" -B board/hello/live_buffer_verify.py --matrix "$CARGO_TARGET_DIR/debug/examples/matrix_pcm" "$elf" "$host/hello"
fi
if [ "$feature" = live-edit64 ]; then
    firmware_cargo build --offline --locked -p echolab-board --example edit_pcm
    "$py" -B board/hello/live_edit_verify.py "$elf" "$host/hello" "$CARGO_TARGET_DIR/debug/examples/edit_pcm"
fi
