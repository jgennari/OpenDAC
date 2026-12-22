#!/bin/sh
# Measure an already-linked player in the Rust simulator.
set -eu
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    echo "usage: $0 ELF [REPORT.tsv]" >&2
    exit 2
fi
case "$1" in
    /*) NANO_RX=$1 ;;
    *) NANO_RX="$PWD/$1" ;;
esac
export NANO_RX
report=""
if [ "$#" -eq 2 ]; then
    case "$2" in
        /*) report=$2 ;;
        *) report="$PWD/$2" ;;
    esac
fi
OPENDAC_METRICS_FILE=$(mktemp "${TMPDIR:-/tmp}/opendac-player-metrics.XXXXXX")
export OPENDAC_METRICS_FILE
trap 'rm -f "$OPENDAC_METRICS_FILE"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
cd "$(dirname "$0")/.."
cargo test --offline --locked --release -p opendac-sim --test dual_core \
    linked_irq_pause_back_and_same_boot_restart -- --ignored --exact --nocapture
if [ ! -s "$OPENDAC_METRICS_FILE" ]; then
    echo "player-metrics: linked replay produced no metrics" >&2
    exit 1
fi
if [ -n "$report" ]; then
    mv "$OPENDAC_METRICS_FILE" "$report"
fi
