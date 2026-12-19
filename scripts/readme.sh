#!/bin/sh
# Render the README from the same firmware image, without opening an audio device.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p echolab-sim
sim="${CARGO_TARGET_DIR:-target}/release/echolab-sim"
image=${1:-target/live-player-verify/thumbv7m-none-eabi/release/menu}
mkdir -p docs/screens
"$sim" --snapshot "$image" docs/emulator.png 1 select 4 select 1
"$sim" --oled "$image" docs/screens/home.png
"$sim" --oled "$image" docs/screens/tools.png 1 select 3
"$sim" --oled "$image" docs/screens/settings.png -1 select
"$sim" --oled "$image" docs/screens/pitch.png 1 select 1 select
"$sim" --oled "$image" docs/screens/wave.png 1 select 2 select 1
"$sim" --oled "$image" docs/screens/noise.png 1 select 3 select 1
"$sim" --oled "$image" docs/screens/stereo.png 1 select 5 select 3
