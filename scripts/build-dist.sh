#!/usr/bin/env bash
# Build all local OpenDAC artifacts into one fresh target/dist directory.
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: scripts/build-dist.sh [--verify] [--version vMAJOR.MINOR.PATCH]

Build the local host simulator, paired OpenDAC player firmware (used by both
the emulator and physical Nano hardware), and web emulator with bundled player
firmware into target/dist/.

  --verify   also run the exhaustive firmware, browser and simulator checks
             (requires Rust llvm-tools or LLVM_OBJDUMP)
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
    cargo run --offline --locked --quiet --target-dir "$root/target" -p opendac-xtask -- "$@"
}

commit=$(git rev-parse HEAD)
dirty=0
if [ -n "$(git status --porcelain)" ]; then
    dirty=1
fi

mkdir -p "$root/target"
lock_dir="$root/target/.build-dist.lock"
if ! mkdir "$lock_dir" 2>/dev/null; then
    if [ ! -s "$lock_dir/pid" ]; then
        echo "build-dist: build lock has no owner PID: $lock_dir" >&2
        exit 1
    fi
    lock_pid=$(cat "$lock_dir/pid")
    if kill -0 "$lock_pid" 2>/dev/null; then
        echo "build-dist: another build-dist is running (PID $lock_pid)" >&2
        exit 1
    fi
    rm -rf "$lock_dir"
    if ! mkdir "$lock_dir" 2>/dev/null; then
        echo "build-dist: could not acquire build lock" >&2
        exit 1
    fi
fi

job_pids=()
cleanup() {
    local code=$?
    trap - EXIT
    trap '' HUP INT TERM
    set +e

    # Include any worker launched just before an interrupt reached start_job.
    local pid signaled=0
    local -a remaining
    remaining=("${job_pids[@]+"${job_pids[@]}"}" $(jobs -pr))
    for pid in "${remaining[@]+"${remaining[@]}"}"; do
        if kill -TERM -- "-$pid" 2>/dev/null; then
            signaled=1
        fi
    done
    if [ "$signaled" -eq 1 ]; then
        sleep 1
    fi
    for pid in "${remaining[@]+"${remaining[@]}"}"; do
        kill -KILL -- "-$pid" 2>/dev/null
        wait "$pid" 2>/dev/null
    done

    if [ -n "${old_dist:-}" ] && [ -e "$old_dist" ]; then
        if [ ! -e "$root/target/dist" ]; then
            mv "$old_dist" "$root/target/dist"
        else
            rm -rf "$old_dist"
        fi
    fi
    if [ -n "${staging:-}" ]; then
        rm -rf "$staging"
    fi
    if [ -n "${meta_dir:-}" ]; then
        rm -rf "$meta_dir"
    fi
    rm -rf "$lock_dir"
    exit "$code"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

printf '%s\n' "$$" > "$lock_dir/pid"
meta_dir=$(mktemp -d "$root/target/.dist-meta.XXXXXX")
staging=$(mktemp -d "$root/target/.dist-staging.XXXXXX")
old_dist="$root/target/.dist-old.$$"
steps_file="$meta_dir/steps.tsv"
checks_file="$meta_dir/checks.tsv"
: > "$steps_file"
: > "$checks_file"
player_elf=$(CARGO_TARGET_DIR= ./scripts/player.sh path)
staged_elf="$staging/firmware/opendac-player.elf"
candidate="$staging/firmware/opendac-player.candidate"

# Give each worker a process group so cleanup can stop Cargo and browser children.
# The worker's commands inherit its group. The parent keeps its foreground
# commands in the caller's group so terminal interrupts reach the parent.
start_job() {
    set -m
    (
        set +m
        trap - EXIT HUP INT TERM
        "$@"
    ) &
    job_pids+=("$!")
    set +m
}

join_jobs() {
    local index pid status
    while [ -n "${job_pids[*]-}" ]; do
        for index in "${!job_pids[@]}"; do
            pid=${job_pids[$index]}
            if kill -0 "$pid" 2>/dev/null; then
                continue
            fi
            status=0
            wait "$pid" || status=$?
            if [ "$status" -ne 0 ]; then
                return "$status"
            fi
            unset 'job_pids[index]'
        done
        if [ -n "${job_pids[*]-}" ]; then
            sleep 0.2
        fi
    done
}

run_recorded() (
    record_file=$1
    check_name=$2
    heading=$3
    shift 3
    started=$SECONDS
    trap '
        status=$?
        if [ "$status" -ne 0 ]; then
            printf "%s\tfailed\t%s\n" "$check_name" "$((SECONDS - started))" >> "$record_file"
            printf "==> %s failed (exit %s)\n" "$heading" "$status" >&2
        fi
        exit "$status"
    ' EXIT
    printf '==> %s\n' "$heading"
    "$@"
    printf '%s\tpassed\t%s\n' "$check_name" "$((SECONDS - started))" >> "$record_file"
)

run_build_step() {
    local name=$1
    shift
    start_job run_recorded "$steps_file" "$name" "$name" "$@"
    join_jobs
}

record_skip() {
    local records=$1 name=$2 note=$3 duration=${4:-0}
    printf '==> %s (skipped: %s)\n' "$name" "$note"
    printf '%s\tskipped\t%s\t%s\n' "$name" "$duration" "$note" >> "$records"
}

run_check() {
    local name=$1
    shift
    run_recorded "$checks_file" "$name" "verify: $name" "$@"
}

build_web() {
    xtask third-party-notices --check
    ./scripts/web.sh
}

build_player_elf() {
    CARGO_TARGET_DIR= ./scripts/player.sh build
    mkdir -p "$staging/firmware"
    cp "$player_elf" "$staged_elf"
    cp "$(dirname "$player_elf")/cal.elf" "$staging/firmware/cal.elf"
}

package_player() {
    mkdir -p "$staging/archives"
    xtask package-player "$version" --elf "$staged_elf" --dist "$staging/archives"
}

stage_web() {
    xtask stage-release "$version" "$commit" \
        --web "$root/target/web" \
        --dist "$staging/archives" \
        --public "$staging/web"
    mkdir -p "$staging/firmware"
    cp "$staging/web/firmware/player.bin" "$staging/firmware/player.bin"
}

measure_player() {
    local metrics_dir="$meta_dir/player-metrics"
    mkdir -p "$metrics_dir"
    CARGO_TARGET_DIR="$root/target" ./scripts/player-metrics.sh \
        "$staged_elf" "$metrics_dir/player.tsv" "$staging/firmware/player-size.json"
}

have_candidate_prereqs() {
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

build_player_candidate() {
    xtask package-hardware "$staged_elf" --output-dir "$staging/firmware"
    test -s "$candidate"
    cmp "$candidate" "$staging/firmware/player.bin"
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
            cp "$root/target/release/opendac-sim" "$staging/OpenDAC"
            chmod +x "$staging/OpenDAC"
            ;;
        Windows)
            cp "$root/target/release/opendac-sim.exe" "$staging/OpenDAC.exe"
            ;;
    esac
}

verify_player_clippy() {
    local role
    for role in cal-worker split-player; do
        CARGO_TARGET_DIR="$root/target/player" cargo clippy --offline --locked --release --target thumbv7m-none-eabi \
            -p opendac-board --bin player --features "$role" -- -D warnings || return 1
    done
}

verify_player_memory() {
    xtask verify-memory "$staged_elf"
}

verify_player_candidate() {
    xtask nano verify "$candidate" "$staged_elf"
}

verify_player() {
    run_check player-clippy verify_player_clippy
    run_check player-memory verify_player_memory
    if [ -f "$candidate" ]; then
        run_check player-candidate verify_player_candidate
    else
        record_skip "$checks_file" player-candidate "local reference files unavailable"
    fi
    run_check player-board-tests bash -euo pipefail -c '
        cargo test --offline --locked -p opendac-board --features audio-engine-output-irq \
            --test flac_decode --test mp3_decode --test usb_personalities --test usb_file
        cargo test --offline --locked -p opendac-board --lib --features audio-engine-output-irq sd::
    '
    xtask keep-firmware "$staged_elf"

    export NANO_RX="$staged_elf"
    run_check player-linked-replay bash -euo pipefail -c '
        cargo test --offline --locked --release -p opendac-sim --lib -- --ignored linked_crash linked_music_usb_file linked_failed_retirement linked_tools_overlay \
            linked_internal_playback_screen_replacement linked_music_preserves_sysram0_candidate linked_paired_image_formats_and_corruption
        cargo test --offline --locked --release -p opendac-sim --bin opendac-sim firmware_ui::wheel -- --ignored
        cargo test --offline --locked --release -p opendac-sim \
            --test dual_core --test audible --test nano --test nano_endurance --test peq_matrix --test lifecycle --test standby --test display_timeout -- \
            --ignored
        cargo test --offline --locked --release -p opendac-sim --lib \
            nano::dual_tests::linked_core_b_serves_requests_and_publishes_pcm -- --ignored --exact
        cargo test --offline --locked --release -p opendac-sim --test nano_sustained \
            sustained_flac -- --ignored --exact --nocapture
    '
}

run_bench_check() {
    local name=$1 action=$2 started=$SECONDS status
    shift 2
    printf '==> verify: %s\n' "$name"
    if ./scripts/bench-verify.sh "$action" --elf "$staged_elf" "$@"; then
        bench_state=passed
        printf '%s\tpassed\t%s\n' "$name" "$((SECONDS - started))" >> "$checks_file"
    else
        status=$?
        if [ "$status" -ne 77 ]; then
            printf '%s\tfailed\t%s\n' "$name" "$((SECONDS - started))" >> "$checks_file"
            printf '==> verify: %s failed (exit %s)\n' "$name" "$status" >&2
            return "$status"
        fi
        bench_state=skipped
        record_skip "$checks_file" "$name" "bench prerequisites unavailable (see build log)" \
            "$((SECONDS - started))"
    fi
}

verify_bench() {
    local name bench_state
    local receipt="$staging/firmware/opendac-player.replay.json"
    run_bench_check bench-loader loader
    local replay_check=bench-replay
    if [ "${REUSE_HARDWARE_REPLAY:-0}" = 1 ]; then
        replay_check=bench-replay-reused
    fi
    local timings="$meta_dir/replays.tsv"
    BENCH_TIMINGS="$timings" run_bench_check "$replay_check" replay --receipt "$receipt"
    if [ "$replay_check" = bench-replay-reused ] && [ "$bench_state" != passed ]; then
        return 1
    fi
    if [ "$bench_state" = passed ] && [ ! -s "$receipt" ]; then
        echo "build-dist: Rust bench verifier produced no receipt" >&2
        return 1
    fi

    if [ "$bench_state" = passed ] && [ "$replay_check" = bench-replay ]; then
        cat "$timings" >> "$checks_file"
        return
    fi
    # These names are the installer receipt contract. The aggregate check
    # records the elapsed time for the four linked playback scenarios.
    for name in hardware-output hardware-irq-restart hardware-irq-unmute hardware-irq-stuck; do
        printf '%s\t%s\t0\tSee %s\n' "$name" "$bench_state" "$replay_check" >> "$checks_file"
    done
}

verify_host_and_web() {
    run_check web-browser ./scripts/web-smoke.sh "$staging/web"
    run_check simulator-clippy cargo clippy --offline --locked -p opendac-sim --all-targets -- -D warnings
    run_check simulator-tests cargo test --offline --locked --release -p opendac-sim
}

verify_native_realtime() {
    NANO_RX="$staging/firmware/player.bin" cargo test --offline --locked --release -p opendac-sim \
        --bin opendac-sim tests::native_running_audio_realtime -- --ignored --exact --nocapture
}

verify_nano_smoke() {
    if [ -n "${NANO_SMOKE_ROLLBACK:-}" ]; then
        if [ ! -s "$NANO_SMOKE_ROLLBACK" ]; then
            printf 'build-dist: rollback image missing or empty at %s\n' "$NANO_SMOKE_ROLLBACK" >&2
            return 2
        fi
        NANO_SMOKE_ROLLBACK="$NANO_SMOKE_ROLLBACK" ./scripts/nano-smoke.sh "$staging/web" --release "$version"
    else
        ./scripts/nano-smoke.sh "$staging/web" --release "$version"
    fi
}

verify_group() {
    checks_file="$meta_dir/$1.tsv"
    shift
    "$@"
}

verify_dist() {
    local group
    export CARGO_TARGET_DIR="$root/target"
    run_check player-panic-audit node scripts/audit-player-panics.mjs --split "$staged_elf" "$staging/firmware/cal.elf"
    start_job verify_group player verify_player
    start_job verify_group bench verify_bench
    start_job verify_group host-web verify_host_and_web
    join_jobs
    for group in player bench host-web; do
        cat "$meta_dir/$group.tsv" >> "$checks_file"
    done

    # Keep CPU-intensive replays and the real-time audio gate apart.
    start_job run_check simulator-native-realtime verify_native_realtime
    join_jobs
    # Require two independent launches against the same immutable staging tree.
    start_job run_check web-firmware verify_nano_smoke
    join_jobs
    start_job run_check web-firmware-repeat verify_nano_smoke
    join_jobs
}

build_started=$(date +%s)

run_build_step web build_web
run_build_step player-build build_player_elf
run_build_step player-package package_player
run_build_step web-stage stage_web
run_build_step player-metrics measure_player
if have_candidate_prereqs; then
    run_build_step player-candidate build_player_candidate
else
    record_skip "$steps_file" player-candidate "local reference files unavailable"
fi
run_build_step simulator build_simulator

if [ "$verify" -eq 1 ]; then
    verify_dist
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
    --player-metrics-dir "$meta_dir/player-metrics"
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
    echo "build-dist: could not publish target/dist" >&2
    exit 1
fi
staging=""
rm -rf "$old_dist"
old_dist=""

printf 'Built %s into %s\n' "$version" "$root/target/dist"
printf 'Manifest: %s\n' "$root/target/dist/manifest.json"
