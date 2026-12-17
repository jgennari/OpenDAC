#!/bin/sh
# Build, emulate and verify a local candidate without contacting any USB device.
set -eu
cd "$(dirname "$0")/.."
profile=${1:?expected hello, menu, rocker, probe, pcm, snapshot, ack, wake, dacid, dacstate, dacmute, loadtone, txproof or rxproof}
shift
case "$profile" in
    hello|menu|rocker|probe|pcm|snapshot|ack|wake|dacid|dacstate|dacmute|loadtone|txproof|rxproof) ;;
    *) exit 2 ;;
esac
export PYTHONDONTWRITEBYTECODE=1
export PYTHON="${PYTHON:-python3}"
if [ "$#" -gt 1 ]; then
    echo "Usage: $0 $profile [factory-backup-directory]" >&2
    exit 2
fi
if [ "$#" -eq 1 ]; then
    "$PYTHON" board/recovery/factory.py "$1"
fi
target=${CARGO_TARGET_DIR:-target}
case "$profile" in
    pcm|snapshot|ack|wake|dacid|dacstate|dacmute|loadtone|txproof|rxproof)
        ./board/hello/check.sh "--$profile"
        elf="$target/$profile/thumbv7m-none-eabi/release/hello" ;;
    rocker|probe)
        ./board/menu/check.sh "--$profile"
        elf="$target/$profile/thumbv7m-none-eabi/release/menu" ;;
    menu)
        ./board/menu/check.sh --legacy
        ./board/menu/check.sh
        elf="$target/thumbv7m-none-eabi/release/menu" ;;
    *)
        "./board/$profile/check.sh"
        elf="$target/thumbv7m-none-eabi/release/$profile" ;;
esac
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
slot="target/$profile-$digest.candidate"
if [ ! -e "$slot" ]; then
    "$PYTHON" board/image/nano.py pack --profile "$profile" "$elf" -o "$slot"
fi
"$PYTHON" board/image/nano.py verify --profile "$profile" "$slot" "$elf"
if [ -n "${HELLO_FACTORY:-}" ]; then
    "$PYTHON" board/hello/reference.py --profile "$profile" "$HELLO_FACTORY" "$slot" "$elf"
fi
echo "Offline slot verified against ELF at $slot"
echo "Not a retail update. No USB access or installation performed."
