#!/bin/sh
# Compare the linked player with the release and measure it in the Rust simulator.
set -eu
if [ "$#" -lt 1 ] || [ "$#" -gt 3 ]; then
    echo "usage: $0 ELF [REPLAY.tsv [SIZE.json]]" >&2
    exit 2
fi
case "$1" in
    /*) NANO_RX=$1 ;;
    *) NANO_RX="$PWD/$1" ;;
esac
export NANO_RX
report=""
if [ "$#" -ge 2 ]; then
    case "$2" in
        /*) report=$2 ;;
        *) report="$PWD/$2" ;;
    esac
fi
if [ "$#" -eq 3 ]; then
    case "$3" in
        /*) set -- --report "$3" ;;
        *) set -- --report "$PWD/$3" ;;
    esac
else
    set --
fi
OPENDAC_METRICS_FILE=$(mktemp "${TMPDIR:-/tmp}/opendac-player-metrics.XXXXXX")
export OPENDAC_METRICS_FILE
trap 'rm -f "$OPENDAC_METRICS_FILE"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
cd "$(dirname "$0")/.."
cargo run --offline --locked --quiet -p opendac-xtask -- player-size "$NANO_RX" "$@"
cargo test --offline --locked --release -p opendac-sim --test dual_core \
    linked_irq_pause_back_and_same_boot_restart -- --ignored --exact --nocapture
if [ ! -s "$OPENDAC_METRICS_FILE" ]; then
    echo "player-metrics: linked replay produced no metrics" >&2
    exit 1
fi
if [ -n "$report" ]; then
    mv "$OPENDAC_METRICS_FILE" "$report"
fi
