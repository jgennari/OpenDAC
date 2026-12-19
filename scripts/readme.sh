#!/bin/sh
# Render the README from the same simulator binary, without opening an audio device.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p echolab-sim
sim="${CARGO_TARGET_DIR:-target}/release/echolab-sim"
mkdir -p docs/screens
"$sim" --snapshot docs/simulator.png back 1 select 4 select 1
"$sim" --oled docs/screens/home.png back
"$sim" --oled docs/screens/tools.png back 1 select 3
"$sim" --oled docs/screens/settings.png back -1 select
"$sim" --oled docs/screens/pitch.png back 1 select 1 select
"$sim" --oled docs/screens/wave.png back 1 select 2 select 1
"$sim" --oled docs/screens/noise.png back 1 select 3 select 1
"$sim" --oled docs/screens/stereo.png back 1 select 5 select 3
