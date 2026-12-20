#!/bin/sh
# Local, offline fixtures only. See docs/quality.md for dependencies.
set -eu
cd "$(dirname "$0")/.."
out="$PWD/target/coverage"
mkdir -p "$out"
cargo llvm-cov --workspace --locked --lcov --output-path "$out/host.lcov"
python=${PYTHON:-python3}
"$python" scripts/coverage_summary.py "$out/host.lcov"

# Run the linked packer integration cases against the Virtual Nano player.
player_target="$PWD/target/live-player-verify"
default_elf="$player_target/thumbv7m-none-eabi/release/menu"
export PLAYER_MEMORY_TEST_ELF="${PLAYER_MEMORY_TEST_ELF:-$default_elf}"
if [ "$PLAYER_MEMORY_TEST_ELF" = "$default_elf" ] && [ ! -s "$default_elf" ]; then
    CARGO_TARGET_DIR="$player_target" PYTHON="$python" ECHOLAB_REFRESH_SIM=0 \
        ./scripts/live-size.sh --player
fi
if [ ! -s "$PLAYER_MEMORY_TEST_ELF" ]; then
    printf 'Coverage: missing player ELF at %s\n' "$PLAYER_MEMORY_TEST_ELF" >&2
    exit 1
fi
export COVERAGE_FILE="$out/python.data" PYTHONDONTWRITEBYTECODE=1
"$python" -m coverage erase
for suite in board/recovery board/image; do
    "$python" -m coverage run --append --branch --source=board,board/image,board/recovery \
        --omit='*/test_*.py,*/loader_check.py' -m unittest discover -s "$suite"
done
"$python" -m coverage report --include='board/image/*,board/recovery/*' -m
