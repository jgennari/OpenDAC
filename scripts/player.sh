#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
exec cargo run --offline --locked --quiet --target-dir target -p opendac-xtask -- player "$@"
