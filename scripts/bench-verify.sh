#!/bin/sh
# Run the offline Rust bench verifiers.
set -eu

usage() {
    cat <<'USAGE'
Usage:
  scripts/bench-verify.sh loader --elf PATH
  scripts/bench-verify.sh replay --elf PATH --receipt PATH

  loader  Verify the installed reference and replay each saved NandBoot2 Loader
          against that reference and the supplied hardware ELF.
  replay  Run the four standard codec IRQ replays and write a new private
          receipt for the supplied hardware ELF. Use a staging path.
          The private bench-gain variant requires its own replay procedure.

Optional environment:
  REUSE_HARDWARE_REPLAY=1  Require a matching verified local receipt for replay.
  BENCH_DATA_DIR      Directory containing saved ref/ and usb/ inputs
                      (default: target/ in this checkout).

Paths passed as arguments or environment overrides are relative to the caller.
Uses saved files only. Exits 77 if prerequisites are missing, 2 for usage
errors, and nonzero on a rejected reference, replay, or receipt.
USAGE
}

fail() {
    printf 'bench-verify: %s\n' "$*" >&2
    exit 1
}

usage_error() {
    usage >&2
    exit 2
}

case "${1:-}" in
    -h|--help) [ "$#" -eq 1 ] || usage_error; usage; exit 0 ;;
    loader|replay) action=$1; shift ;;
    *) usage_error ;;
esac

elf=
receipt=
while [ "$#" -gt 0 ]; do
    [ "$#" -ge 2 ] && [ -n "$2" ] || usage_error
    case "$1:$2" in
        *:-*) usage_error ;;
    esac
    case "$1" in
        --elf) [ -z "$elf" ] || usage_error; elf=$2 ;;
        --receipt) [ -z "$receipt" ] || usage_error; receipt=$2 ;;
        *) usage_error ;;
    esac
    shift 2
done
case "$action" in
    loader) [ -n "$elf" ] && [ -z "$receipt" ] || usage_error ;;
    replay) [ -n "$elf" ] && [ -n "$receipt" ] || usage_error ;;
esac

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd -P)
caller=$(pwd -P)
absolute() {
    case "$1" in
        /*) printf '%s\n' "$1" ;;
        *) printf '%s/%s\n' "$caller" "$1" ;;
    esac
}

elf=$(absolute "$elf")
[ -f "$elf" ] && [ -r "$elf" ] || fail "expected a readable ELF at $elf"

if [ "$action" = loader ]; then
    data=$(absolute "${BENCH_DATA_DIR:-$root/target}")
    set -- verify-loader --elf "$elf" --data "$data"
else
    receipt=$(absolute "$receipt")
    set -- verify-replay --elf "$elf" --receipt "$receipt"
    if [ "${REUSE_HARDWARE_REPLAY:-0}" = 1 ]; then
        set -- "$@" --reuse "$root/target/dist"
    elif [ -n "${BENCH_TIMINGS:-}" ]; then
        set -- "$@" --timings "$(absolute "$BENCH_TIMINGS")"
    fi
fi

[ ! -L "$root/target" ] || fail "expected a local target directory"
cd "$root"
exec cargo run --offline --locked --quiet -p opendac-xtask -- "$@"
