#!/bin/sh
# Render the README from the same firmware image, without opening an audio device.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p opendac-sim
sim="${CARGO_TARGET_DIR:-target}/release/opendac-sim"
image=${1:-$(CARGO_TARGET_DIR= ./scripts/player.sh virtual path)}
mkdir -p docs/simulator/screens
"$sim" --snapshot "$image" docs/simulator/emulator.png 1 select 4 select 1
"$sim" --oled "$image" docs/simulator/screens/home.png
"$sim" --oled "$image" docs/simulator/screens/tools.png 1 select 3
"$sim" --oled "$image" docs/simulator/screens/settings.png -1 select
"$sim" --oled "$image" docs/simulator/screens/pitch.png 1 select 1 select
"$sim" --oled "$image" docs/simulator/screens/wave.png 1 select 2 select 1
"$sim" --oled "$image" docs/simulator/screens/noise.png 1 select 3 select 1
"$sim" --oled "$image" docs/simulator/screens/stereo.png 1 select 5 select 3
