#!/bin/sh
# Offline only. Use a fresh directory so a failed run cannot reuse old output.
set -eu
cd "$(dirname "$0")/.."
slot=${1:-"$(cat target/usb/backup-path)/slot-0.bin"}
python=${PYTHON:-target/board-venv/bin/python}
export PYTHONPATH="target/ref${PYTHONPATH:+:$PYTHONPATH}"
mkdir -p target
out=$(mktemp -d target/stock-trace.XXXXXXXX)
trace() {
    "$python" -B "board/research/$1.py" "$slot" > "$out/$2"
}
trace trace_hooks hooks.json
"$python" -B board/research/recorder.py --selftest
"$python" -B board/research/trace_startup.py "$slot" --self-test
trace trace_startup startup.jsonl
trace trace_probe probe.json
trace trace_exit exit.jsonl
trace analog_controls poweroff.txt
echo "Offline stock trace checks passed in $out"
