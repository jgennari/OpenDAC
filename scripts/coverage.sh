#!/bin/sh
# Local, offline fixtures only. See docs/quality.md for dependencies.
set -eu
cd "$(dirname "$0")/.."
out="$PWD/target/coverage"
mkdir -p "$out"
cargo llvm-cov --workspace --locked --lcov --output-path "$out/host.lcov"
python=${PYTHON:-python3}
"$python" scripts/coverage_summary.py "$out/host.lcov"

# Enable ELF integration cases even on a clean checkout.
cargo build --locked --release -p echolab-board --target thumbv7m-none-eabi --bin hello
export COVERAGE_FILE="$out/python.data" PYTHONDONTWRITEBYTECODE=1
"$python" -m coverage erase
for suite in board/recovery board/image; do
    "$python" -m coverage run --append --branch --source=board,board/image,board/recovery \
        --omit='*/test_*.py,*/loader_check.py' -m unittest discover -s "$suite"
done
"$python" -m coverage report --include='board/image/*,board/recovery/*,board/verify.py' -m
