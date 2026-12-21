#!/usr/bin/env bash
# Build all local OpenDAC artifacts into one fresh target/dist directory.
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: scripts/build-dist.sh [--verify] [--version vMAJOR.MINOR.PATCH]

Build the local host simulator, Virtual Nano player, web emulator with bundled
player firmware, and hardware firmware into target/dist/.

  --verify   also run the exhaustive firmware, browser and simulator checks
  --version  version stamped into archives and site (default: v0.0.0)

Windows and Linux simulator archives are produced by CI on their own hosts.
USAGE
}

verify=0
version=v0.0.0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --verify)
            verify=1
            ;;
        --version)
            if [ "$#" -lt 2 ]; then
                usage >&2
                exit 2
            fi
            version=$2
            shift
            ;;
        --version=*)
            version=${1#--version=}
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "build-dist: unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done
if ! [[ "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "build-dist: expected --version vMAJOR.MINOR.PATCH, got '$version'" >&2
    exit 2
fi

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
unset CARGO_BUILD_TARGET CARGO_PROFILE_RELEASE_OPT_LEVEL CARGO_PROFILE_RELEASE_LTO

case "$(uname -s)" in
    Darwin)
        host_system=Darwin
        ;;
    Linux)
        host_system=Linux
        ;;
    MINGW*|MSYS*|CYGWIN*)
        host_system=Windows
        ;;
    *)
        echo "build-dist: unsupported host: $(uname -s)" >&2
        exit 1
        ;;
esac
host_arch=$(uname -m | tr '[:upper:]' '[:lower:]')
case "$host_arch" in
    amd64) host_arch=x86_64 ;;
    aarch64) host_arch=arm64 ;;
esac

xtask() {
    cargo run --offline --locked --quiet --target-dir "$root/target" -p echolab-xtask -- "$@"
}

commit=$(git rev-parse HEAD)
dirty=0
if [ -n "$(git status --porcelain)" ]; then
    dirty=1
fi

mkdir -p "$root/target"
lock_dir="$root/target/.build-dist.lock"
if mkdir "$lock_dir" 2>/dev/null; then
    echo "$$" > "$lock_dir/pid"
else
    if [ -f "$lock_dir/pid" ] && kill -0 "$(cat "$lock_dir/pid")" 2>/dev/null; then
        echo "build-dist: another build-dist is running (PID $(cat "$lock_dir/pid"))" >&2
        exit 1
    fi
    rm -rf "$lock_dir"
    if ! mkdir "$lock_dir" 2>/dev/null; then
        echo "build-dist: could not acquire build lock" >&2
        exit 1
    fi
    echo "$$" > "$lock_dir/pid"
fi

meta_dir=$(mktemp -d "$root/target/.dist-meta.XXXXXX")
staging=$(mktemp -d "$root/target/.dist-staging.XXXXXX")
old_dist="$root/target/.dist-old.$$"
steps_file="$meta_dir/steps.tsv"
checks_file="$meta_dir/checks.tsv"
: > "$steps_file"
: > "$checks_file"
hardware_candidate=no

cleanup() {
    local code=$?
    trap - EXIT INT TERM
    if [ -n "${staging:-}" ] && [ -d "$staging" ]; then
        rm -rf "$staging"
    fi
    if [ -n "${meta_dir:-}" ] && [ -d "$meta_dir" ]; then
        rm -rf "$meta_dir"
    fi
    if [ -n "${old_dist:-}" ] && [ -e "$old_dist" ]; then
        if [ ! -e "$root/target/dist" ]; then
            mv "$old_dist" "$root/target/dist"
        else
            rm -rf "$old_dist"
        fi
    fi
    if [ -n "${lock_dir:-}" ] && [ -d "$lock_dir" ]; then
        rm -rf "$lock_dir"
    fi
    exit "$code"
}
trap cleanup EXIT INT TERM

run_build_step() {
    local name=$1
    shift
    local started=$SECONDS
    printf '==> %s\n' "$name"
    if "$@"; then
        printf '%s\tpassed\t%s\n' "$name" "$((SECONDS - started))" >> "$steps_file"
    else
        local status=$?
        printf '%s\tfailed\t%s\n' "$name" "$((SECONDS - started))" >> "$steps_file"
        exit "$status"
    fi
}

record_skipped_step() {
    local name=$1
    local note=$2
    printf '==> %s (skipped: %s)\n' "$name" "$note"
    printf '%s\tskipped\t0\t%s\n' "$name" "$note" >> "$steps_file"
}

run_check() {
    local name=$1
    shift
    local started=$SECONDS
    printf '==> verify: %s\n' "$name"
    if "$@"; then
        printf '%s\tpassed\t%s\n' "$name" "$((SECONDS - started))" >> "$checks_file"
    else
        local status=$?
        printf '%s\tfailed\t%s\n' "$name" "$((SECONDS - started))" >> "$checks_file"
        exit "$status"
    fi
}

build_web() {
    xtask third-party-notices --check
    ./scripts/web.sh
}

build_player_elf() {
    CARGO_TARGET_DIR="$root/target/live-player-verify" \
        ./scripts/live-size.sh --player-build
}

verify_player() {
    ECHOLAB_REFRESH_SIM=0 \
        CARGO_TARGET_DIR="$root/target/live-player-verify" \
        ./scripts/live-size.sh --player
}

package_player() {
    mkdir -p "$staging/archives"
    xtask package-player "$version" \
        --elf "$root/target/live-player-verify/thumbv7m-none-eabi/release/menu" \
        --dist "$staging/archives"
}

stage_web() {
    xtask stage-release "$version" "$commit" \
        --web "$root/target/web" \
        --dist "$staging/archives" \
        --public "$staging/web"
    mkdir -p "$staging/firmware"
    cp "$staging/web/firmware/player.bin" "$staging/firmware/player.bin"
}

build_hardware_elf() {
    CARGO_TARGET_DIR="$root/target/hardware-player" ./scripts/native-player.sh ci
    mkdir -p "$staging/firmware"
    cp "$root/target/hardware-player/thumbv7m-none-eabi/release/menu" \
       "$staging/firmware/opendac-native.elf"
}

have_hardware_candidate_prereqs() {
    local raw found=0 backup=""
    for raw in "$root"/target/ref/NANO_*.img.raw; do
        if [ -f "$raw" ]; then
            found=1
            break
        fi
    done
    [ "$found" -eq 1 ] || return 1
    [ -f "$root/target/usb/backup-path" ] || return 1
    IFS= read -r backup < "$root/target/usb/backup-path" || true
    [ -n "$backup" ] && [ -f "$backup/slot-0.bin" ] || return 1
}

build_hardware_candidate() {
    xtask live-package \
        "$root/target/hardware-player/thumbv7m-none-eabi/release/menu" \
        --profile menu192-native \
        --output-dir "$staging/firmware"
    hardware_candidate=yes
}

build_simulator() {
    mkdir -p "$staging/archives"
    (
        export CARGO_TARGET_DIR="$root/target"
        xtask package-simulator "$version" --dist "$staging/archives"
    )
    case "$host_system" in
        Darwin)
            local archive="$staging/archives/opendac-simulator-macos-${host_arch}-${version}.zip"
            local unpack="$staging/.host-unpack"
            mkdir -p "$unpack"
            ditto -x -k "$archive" "$unpack"
            mv "$unpack/opendac-simulator-macos-${host_arch}-${version}/OpenDAC.app" \
               "$staging/OpenDAC.app"
            rm -rf "$unpack"
            ;;
        Linux)
            cp "$root/target/release/echolab-sim" "$staging/OpenDAC"
            chmod +x "$staging/OpenDAC"
            ;;
        Windows)
            cp "$root/target/release/echolab-sim.exe" "$staging/OpenDAC.exe"
            ;;
    esac
}

verify_hardware_clippy() {
    CARGO_TARGET_DIR="$root/target/hardware-player" \
        cargo clippy --offline --locked --release --target thumbv7m-none-eabi \
        -p echolab-board --bin menu --features audio-engine-output-irq -- -D warnings
}

verify_hardware_memory() {
    xtask verify-memory \
        "$root/target/hardware-player/thumbv7m-none-eabi/release/menu" \
        --profile menu192-native
}

# Linked Rust replays use the built hardware ELF directly.
linked_test() {
    local test=$1
    local filter=$2
    NANO_RX="$root/target/hardware-player/thumbv7m-none-eabi/release/menu" \
        CARGO_TARGET_DIR="$root/target" \
        cargo test --offline --locked --release -p echolab-sim --test "$test" "$filter" -- \
        --ignored --exact
}

verify_hardware_output() {
    linked_test audible live_ep0_enumerates_and_ntc1_modes_round_trip
}

verify_hardware_irq_restart() {
    linked_test dual_core linked_irq_pause_back_and_same_boot_restart
}

verify_hardware_irq_unmute() {
    linked_test audible linked_mode2_unmute_readback_fault_retires_silent
}

verify_hardware_irq_stuck() {
    linked_test audible linked_mode2_stuck_dma_quarantines_and_mutes
}

verify_hardware_candidate() {
    xtask nano verify \
        "$staging/firmware/opendac-native.candidate" \
        "$root/target/hardware-player/thumbv7m-none-eabi/release/menu" \
        --profile menu192-native
}

verify_simulator_clippy() {
    CARGO_TARGET_DIR="$root/target" cargo clippy --offline --locked -p echolab-sim --all-targets -- -D warnings
}

verify_simulator_tests() {
    CARGO_TARGET_DIR="$root/target" cargo test --offline --locked --release -p echolab-sim
}

verify_web_smoke() {
    ./scripts/web-smoke.sh "$staging/web"
}

verify_nano_smoke() {
    ./scripts/nano-smoke.sh "$staging/web" --release "$version"
}

build_started=$(date +%s)

run_build_step web build_web
run_build_step player-build build_player_elf
if [ "$verify" -eq 1 ]; then
    run_check virtual-nano verify_player
fi
run_build_step player-package package_player
run_build_step web-stage stage_web
run_build_step hardware-elf build_hardware_elf
if have_hardware_candidate_prereqs; then
    run_build_step hardware-candidate build_hardware_candidate
else
    record_skipped_step hardware-candidate "local reference files unavailable"
fi
run_build_step simulator build_simulator

if [ "$verify" -eq 1 ]; then
    run_check hardware-clippy verify_hardware_clippy
    run_check hardware-memory verify_hardware_memory
    run_check hardware-output verify_hardware_output
    run_check hardware-irq-restart verify_hardware_irq_restart
    run_check hardware-irq-unmute verify_hardware_irq_unmute
    run_check hardware-irq-stuck verify_hardware_irq_stuck
    if [ "$hardware_candidate" = yes ]; then
        run_check hardware-candidate verify_hardware_candidate
    fi
    run_check simulator-clippy verify_simulator_clippy
    run_check simulator-tests verify_simulator_tests
    run_check web-browser verify_web_smoke
    run_check web-firmware verify_nano_smoke
fi

build_finished=$(date +%s)
verification_status=not-run
if [ "$verify" -eq 1 ]; then
    verification_status=passed
fi
manifest_args=(
    --version "$version"
    --commit "$commit"
    --started "$build_started"
    --finished "$build_finished"
    --steps-file "$steps_file"
    --checks-file "$checks_file"
    --verification-status "$verification_status"
)
if [ "$dirty" -eq 1 ]; then
    manifest_args+=(--dirty)
fi
xtask dist-manifest "$staging" "${manifest_args[@]}"

if [ -e "$root/target/dist" ]; then
    mv "$root/target/dist" "$old_dist"
fi
if ! mv "$staging" "$root/target/dist"; then
    if [ -e "$old_dist" ]; then
        mv "$old_dist" "$root/target/dist"
    fi
    echo "build-dist: could not publish target/dist" >&2
    exit 1
fi
staging=""
rm -rf "$old_dist"
old_dist=""

printf 'Built %s into %s\n' "$version" "$root/target/dist"
printf 'Manifest: %s\n' "$root/target/dist/manifest.json"
