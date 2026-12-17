#!/bin/sh
# Local fixtures only. No USB access or output firmware.
set -eu
cd "$(dirname "$0")/.."
slot=${1:-"$(cat target/usb/backup-path)/slot-0.bin"}
elf=${2:-target/deploy/menu.elf}
python=${PYTHON:-target/board-venv/bin/python}
export PYTHONPATH="board/research:target/ref${PYTHONPATH:+:$PYTHONPATH}"
mkdir -p target
out=$(mktemp -d target/stock-options.XXXXXXXX)
echo "Offline reports in $out"
"$python" -B board/research/driver_slice.py "$slot" > "$out/slice.json"
status=0
"$python" -B board/research/driver_layout.py "$slot" "$elf" > "$out/layout.txt" || status=$?
# A collision is the expected negative control. A traceback is also exit 1.
if [ "$status" != 1 ] || ! grep -qx 'Result: conflict' "$out/layout.txt"; then
    cat "$out/layout.txt" >&2
    echo "Expected the original stock layout to collide with Live" >&2
    exit 1
fi
"$python" -B board/research/driver_relocate.py "$slot" "$elf"
"$python" -B board/research/hybrid_usb.py "$slot" > "$out/usb.txt"
"$python" -B board/research/hybrid_pcm.py "$slot"
"$python" -B - "$slot" <<'PY'
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import sys

import driver_slice
import hybrid_pcm
import hybrid_usb
from trace_startup import read_slot, require

slot = read_slot(Path(sys.argv[1]))
patched = hybrid_pcm.overlay(slot)
require(len(slot) == len(patched) and slot != patched, "missing or resized PCM overlay")
# Verify that the PCM changes preserve the observed codec and USB paths.
require(driver_slice.check(slot) == driver_slice.check(patched), "codec replay changed")
def usb_evidence(image):
    with redirect_stdout(StringIO()) as report:
        hybrid_usb.verify(image)
    return report.getvalue()

require(usb_evidence(slot) == usb_evidence(patched), "USB evidence changed")
PY
echo "Offline driver and PCM checks passed. Codec replay and USB anchors match stock."
