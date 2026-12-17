#!/bin/sh
# Local macOS bench only. Default mode builds and checks without opening USB.
set -eu
cd "$(dirname "$0")/.."
exec target/usb/env/bin/python -B scripts/deploy.py "$@"
