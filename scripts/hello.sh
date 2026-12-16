#!/bin/sh
# Build, emulate and verify a local candidate without contacting any USB device.
set -eu
cd "$(dirname "$0")/.."
export PYTHONDONTWRITEBYTECODE=1
export PYTHON="${PYTHON:-python3}"
if [ "$#" -gt 1 ]; then
    echo "Usage: $0 [factory-backup-directory]" >&2
    exit 2
fi
if [ "$#" -eq 1 ]; then
    "$PYTHON" board/recovery/factory.py "$1"
fi
./board/hello/check.sh
elf="${CARGO_TARGET_DIR:-target}/thumbv7m-none-eabi/release/hello"
mkdir -p target
# Keep previous builds for comparison. Always revalidate a cached candidate.
digest=$("$PYTHON" - "$elf" <<'PY'
from hashlib import sha256
from pathlib import Path
import sys
h = sha256(Path(sys.argv[1]).read_bytes())
h.update(Path("board/image/nano.py").read_bytes())
print(h.hexdigest()[:16])
PY
)
slot="target/hello-$digest.candidate"
if [ ! -e "$slot" ]; then
    "$PYTHON" board/image/nano.py pack "$elf" -o "$slot"
fi
"$PYTHON" board/image/nano.py verify "$slot" "$elf"
if [ -n "${HELLO_FACTORY:-}" ]; then
    "$PYTHON" board/hello/reference.py "$HELLO_FACTORY" "$slot" "$elf"
fi
echo "Offline slot verified against ELF at $slot"
echo "Not a retail update. No USB access or installation performed."
