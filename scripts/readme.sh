#!/bin/sh
# Render the README from the same simulator binary, without opening an audio device.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p echolab-sim
sim="${CARGO_TARGET_DIR:-target}/release/echolab-sim"
mkdir -p docs/screens
"$sim" --snapshot docs/simulator.png 4 select 1
"$sim" --oled docs/screens/pitch.png 1 select
"$sim" --oled docs/screens/wave.png 2 select 1
"$sim" --oled docs/screens/noise.png 3 select 1
"$sim" --oled docs/screens/stereo.png 5 select 3
