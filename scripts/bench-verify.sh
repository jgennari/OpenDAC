#!/bin/sh
# Run the v0.2.7 offline bench verifier from an isolated local checkout.
set -eu

usage() {
    cat <<'USAGE'
Usage:
  scripts/bench-verify.sh loader --elf PATH
  scripts/bench-verify.sh replay --elf PATH --receipt PATH

  loader  Verify the installed reference and replay each saved NandBoot2 Loader
          against that reference and the supplied menu192-native ELF.
  replay  Run the four standard codec IRQ replays and write a new private
          receipt for the supplied menu192-native ELF. Use a staging path.
          The private bench-gain variant requires its own replay procedure.

Optional environment:
  REUSE_HARDWARE_REPLAY=1  Require a matching verified local receipt for replay.
  BENCH_TOOLS_SOURCE  Local Git repository containing the pinned revision
                      (default: sibling ../EchoLab).
  BENCH_DATA_DIR      Directory containing saved ref/ and usb/ inputs
                      (default: target/ in BENCH_TOOLS_SOURCE).
  PYTHON              Interpreter with pyelftools 0.32 and Unicorn 2.1.4.
                      Defaults to local board/release venvs, then python3.

Paths passed as arguments or environment overrides are relative to the caller.
Uses saved files only. Exits 77 if prerequisites are missing, 2 for usage
errors, and nonzero on a rejected reference, replay, or receipt.
USAGE
}

skip() {
    printf 'bench-verify: skipped: %s\n' "$*" >&2
    exit 77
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

# The v0.2.7 main revision includes the replay tools used by the installer.
pin=df1593618091516e51ef7fc995c5499cdf129357
source=$(absolute "${BENCH_TOOLS_SOURCE:-$root/../EchoLab}")
data=$(absolute "${BENCH_DATA_DIR:-$source/target}")
elf=$(absolute "$elf")
[ -f "$elf" ] && [ -r "$elf" ] || fail "expected a readable ELF at $elf"

if [ "$action" = replay ]; then
    receipt=$(absolute "$receipt")
    [ ! -e "$receipt" ] && [ ! -L "$receipt" ] || fail "receipt already exists: $receipt"
    [ -d "$(dirname "$receipt")" ] || fail "receipt directory does not exist"
fi

# Read the committed tree only. Git's lazy fetch is disabled even for a partial
# clone. Avoid checking out any branch, hooks, cached tools, or working files.
pinned_git() {
    GIT_ALLOW_PROTOCOL= GIT_NO_LAZY_FETCH=1 GIT_NO_REPLACE_OBJECTS=1 git -C "$source" "$@"
}
command -v git >/dev/null 2>&1 || skip "Git is unavailable"
pinned_git cat-file -e "$pin^{commit}" 2>/dev/null ||
    skip "pinned v0.2.7 revision $pin is unavailable in $source"

static_file() {
    [ -f "$1" ] && [ -r "$1" ] && [ ! -L "$1" ]
}

if [ "$action" = loader ]; then
    set -- "$data"/ref/NANO_*.img.raw
    [ -e "$1" ] || [ -L "$1" ] || skip "saved Loader files are unavailable in $data/ref"
    for raw do
        static_file "$raw" || fail "expected a readable regular Loader file: $raw"
    done
    pointer="$data/usb/backup-path"
    [ -e "$pointer" ] || [ -L "$pointer" ] || skip "saved backup-path is unavailable"
    static_file "$pointer" || fail "expected a readable regular backup-path file"
    [ "$(wc -c < "$pointer")" -le 4096 ] || fail "saved backup-path exceeds 4096 bytes"
    backup=$(cat "$pointer")
    case "$backup" in
        /*) ;;
        *) fail "expected an absolute backup directory in backup-path" ;;
    esac
    slot="$backup/slot-0.bin"
    [ -e "$slot" ] || [ -L "$slot" ] || skip "saved primary slot is unavailable"
    static_file "$slot" || fail "expected a readable regular primary slot file"
else
    for tool in rustc flac ffmpeg; do
        command -v "$tool" >/dev/null 2>&1 || skip "$tool is unavailable"
    done
fi

try_python() {
    "$1" -EsB -c '
import sys
import elftools
import unicorn
assert sys.version_info >= (3, 12)
assert elftools.__version__ == "0.32"
assert unicorn.__version__ == "2.1.4"
' >/dev/null 2>&1
}

python=
if [ -n "${PYTHON:-}" ]; then
    case "$PYTHON" in
        */*) interpreter=$(absolute "$PYTHON") ;;
        *) interpreter=$(command -v "$PYTHON" || true) ;;
    esac
    if [ -n "$interpreter" ] && try_python "$interpreter"; then
        python=$interpreter
    fi
else
    for interpreter in "$root/target/board-venv/bin/python" "$root/target/release-venv/bin/python" \
                       "$data/board-venv/bin/python" "$data/release-venv/bin/python" \
                       "$(command -v python3 || true)"; do
        if [ -n "$interpreter" ] && try_python "$interpreter"; then
            python=$interpreter
            break
        fi
    done
fi
[ -n "$python" ] || skip "need Python 3.12+ with pyelftools 0.32 and Unicorn 2.1.4"
python=$(absolute "$python")

umask 077
[ ! -L "$root/target" ] || fail "expected a local target directory"
mkdir -p "$root/target"
work=$(mktemp -d "$root/target/bench-tools-v0.2.7.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
trap 'exit 1' HUP INT TERM
# Only the bench code and its fixtures are needed. All writes go to this
# private checkout or the new receipt, even when reading main's saved data.
pinned_git archive --output="$work/source.tar" "$pin" board/hello board/image board/tests/fixtures scripts
tar -xf "$work/source.tar" -C "$work"
rm "$work/source.tar"
cd "$work"

run_python() {
    "$python" -EsBu "$@"
}

profile=menu192-native
if [ "$action" = loader ]; then
    mkdir -p target/usb
    printf '%s\n' "$backup" > target/usb/backup-path
    run_python board/image/nano.py reference
    for raw do
        run_python board/image/loader_check.py "$raw" "$elf" --profile "$profile" --reference
    done
    exit
fi

export RUSTUP_AUTO_INSTALL=0
sysroot=$(rustc --print sysroot) || skip "Rust sysroot is unavailable"
set -- "$sysroot"/lib/rustlib/*/bin/llvm-objdump
[ "$#" -eq 1 ] && [ -x "$1" ] || skip "need one llvm-objdump from llvm-tools-preview"
identity="$work/replay-identity.json"
run_python scripts/hardware_replay.py capture --elf "$elf" --identity "$identity"
if [ "${REUSE_HARDWARE_REPLAY:-0}" = 1 ]; then
    # The receipt belongs to the previous local bundle. The replay sources
    # and tools used to compute the current identity live in this checkout.
    run_python - "$root/target" "$identity" <<'PYREPLAY'
import json
import sys
from hashlib import sha256
from pathlib import Path
from scripts import hardware_replay as replay

target, current = map(Path, sys.argv[1:])
bundle = target / "dist"
for directory in (target, bundle, bundle / "firmware"):
    replay.trusted_path(directory, directory=True)
manifest = json.loads(replay.read_record(bundle / "manifest.json"))
verification = manifest["verification"]
if manifest["schema"] != 1 or verification["status"] != "passed":
    raise ValueError("Prior bundle is unverified")
for name in replay.CHECK_NAMES:
    if [c["status"] for c in verification["checks"] if c["name"] == name] != ["passed"]:
        raise ValueError(f"Missing successful check {name}")
previous = replay.read_record(bundle / replay.RECEIPT_PATH)
elf = bundle / replay.ELF_PATH
replay.trusted_path(elf)
digest = replay.digest(elf)
for path, expected in ((replay.ELF_PATH, digest), (replay.RECEIPT_PATH, sha256(previous).hexdigest())):
    if [a["sha256"] for a in manifest["artifacts"] if a["path"] == path] != [expected]:
        raise ValueError(f"Artifact differs from verified manifest: {path}")
identity = json.loads(current.read_bytes())
if digest != identity["elf_sha256"] or json.loads(previous) != identity:
    raise ValueError("Hardware replay inputs changed. Run without REUSE_HARDWARE_REPLAY")
PYREPLAY
    run_python scripts/hardware_replay.py publish --elf "$elf" --identity "$identity" --receipt "$receipt"
    echo "Reused matching private hardware replay"
    exit 0
fi
# Reuse the pinned scheduler's bounded parallelism and fail-fast process
# group cleanup. Only run the scenarios covered by the replay identity.
run_python - "$elf" "$profile" "${BENCH_TIMINGS:-$work/timings.tsv}" <<'PYPARALLEL'
import runpy
import signal
import sys
from scripts import hardware_replay as replay

def interrupted(signum, _frame):
    raise SystemExit(128 + signum)

for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGINT):
    signal.signal(sig, interrupted)

runner = runpy.run_path("scripts/verify-dist.py")
elf, profile, timings = sys.argv[1:]

def check(name, script, *options):
    command = (sys.executable, "-EsBu", "board/hello/" + script, elf, "--profile", profile, *options)
    return runner["Check"](name, command)

output, *irq_names = replay.CHECK_NAMES
checks = [check(name, "live_engine_irq_verify.py", "--codec-irq", *args)
          for name, args in zip(irq_names, replay.SHARED_IRQ_SCENARIOS, strict=True)]
checks.append(check(output, "live_output_profile_verify.py"))
with open(timings, "x") as records:
    runner["run_checks"](checks, records)
PYPARALLEL
run_python scripts/hardware_replay.py publish --elf "$elf" --identity "$identity" --receipt "$receipt"
