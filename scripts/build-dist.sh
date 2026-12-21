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

try_python() {
    [ -n "${1:-}" ] || return 1
    command -v "$1" >/dev/null 2>&1 || return 1
    "$1" -c 'import elftools' >/dev/null 2>&1
}

python_override=${PYTHON:-}
PYTHON=""
if [ -n "$python_override" ] && try_python "$python_override"; then
    PYTHON=$python_override
else
    for candidate in "$root/target/board-venv/bin/python" \
                     "$root/target/release-venv/bin/python" \
                     python3 python; do
        if try_python "$candidate"; then
            PYTHON=$candidate
            break
        fi
    done
fi
if [ -z "$PYTHON" ]; then
    cat >&2 <<'ERROR'
build-dist: Python with pyelftools is required (pyelftools==0.32 and unicorn==2.1.4
for --verify). Create the local environment with:
  python3 -m venv target/board-venv
  target/board-venv/bin/python -m pip install pyelftools==0.32 unicorn==2.1.4
or set PYTHON to a suitable interpreter.
ERROR
    exit 1
fi
export PYTHON
if [ "$verify" -eq 1 ] && ! "$PYTHON" -c 'import elftools, unicorn' >/dev/null 2>&1; then
    echo "build-dist: --verify requires pyelftools and unicorn in $PYTHON" >&2
    exit 1
fi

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

verify_pid=""

cleanup() {
    local code=$?
    trap - EXIT
    trap '' INT TERM
    if [ -n "$verify_pid" ]; then
        kill -TERM "$verify_pid" 2>/dev/null || true
        wait "$verify_pid" || true
    fi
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
    rm -rf "$lock_dir"
    exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

meta_dir=$(mktemp -d "$root/target/.dist-meta.XXXXXX")
staging=$(mktemp -d "$root/target/.dist-staging.XXXXXX")
old_dist="$root/target/.dist-old.$$"
steps_file="$meta_dir/steps.tsv"
checks_file="$meta_dir/checks.tsv"
: > "$steps_file"
: > "$checks_file"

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
    "$PYTHON" -B scripts/third_party_notices.py --check || return
    ./scripts/web.sh
}

build_player_elf() {
    CARGO_TARGET_DIR="$root/target/live-player-verify" \
        ./scripts/live-size.sh --player-build
}

package_player() {
    mkdir -p "$staging/archives" || return
    "$PYTHON" -B scripts/package-player.py "$version" \
        --elf "$root/target/live-player-verify/thumbv7m-none-eabi/release/menu" \
        --dist "$staging/archives"
}

stage_web() {
    "$PYTHON" -B scripts/stage-release.py "$version" "$commit" \
        --web "$root/target/web" \
        --dist "$staging/archives" \
        --public "$staging/web" || return
    mkdir -p "$staging/firmware" || return
    cp "$staging/web/firmware/player.bin" "$staging/firmware/player.bin"
}

build_hardware_elf() {
    CARGO_TARGET_DIR="$root/target/hardware-player" ./scripts/native-player.sh ci || return
    mkdir -p "$staging/firmware" || return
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
    "$PYTHON" -c 'import elftools' >/dev/null 2>&1
}

build_hardware_candidate() {
    "$PYTHON" -B scripts/live_package.py \
        "$staging/firmware/opendac-native.elf" \
        --profile menu192-native \
        --output-dir "$meta_dir/hardware-package" || return
    mv "$meta_dir/hardware-package/opendac-native.candidate" "$staging/firmware/"
}

build_simulator() {
    mkdir -p "$staging/archives" || return
    CARGO_TARGET_DIR="$root/target" \
        "$PYTHON" -B scripts/package-simulator.py "$version" \
        --dist "$staging/archives" || return
    case "$host_system" in
        Darwin)
            local archive="$staging/archives/opendac-simulator-macos-${host_arch}-${version}.zip"
            local unpack="$staging/.host-unpack"
            mkdir -p "$unpack" || return
            ditto -x -k "$archive" "$unpack" || return
            mv "$unpack/opendac-simulator-macos-${host_arch}-${version}/OpenDAC.app" \
               "$staging/OpenDAC.app" || return
            rm -rf "$unpack"
            ;;
        Linux)
            cp "$root/target/release/echolab-sim" "$staging/OpenDAC" || return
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

build_started=$(date +%s)
if [ "$verify" -eq 1 ]; then
    run_check hardware-clippy verify_hardware_clippy
fi

run_build_step web build_web
run_build_step player-build build_player_elf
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
    hardware_elf="$staging/firmware/opendac-native.elf"
    hardware_identity="$meta_dir/hardware-replay-identity.json"
    "$PYTHON" -B scripts/hardware_replay.py capture \
        --elf "$hardware_elf" --identity "$hardware_identity"
    "$PYTHON" -B scripts/verify-dist.py "$staging" "$checks_file" "$version" &
    verify_pid=$!
    verify_status=0
    wait "$verify_pid" || verify_status=$?
    verify_pid=""
    if [ "$verify_status" -ne 0 ]; then
        exit "$verify_status"
    fi
    "$PYTHON" -B scripts/hardware_replay.py publish \
        --elf "$hardware_elf" --identity "$hardware_identity" \
        --receipt "$staging/firmware/opendac-native.replay.json"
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
"$PYTHON" -B scripts/dist_manifest.py "$staging" "${manifest_args[@]}"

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
