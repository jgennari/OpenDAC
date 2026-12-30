# Nano wheel detents during live playback

The operator heard the live 48 kHz sine tool running on battery and reported that a frequency update sometimes took two physical clicks. They also saw tearing on the OLED when the frequency changed. This investigation covers wheel input. Visible OLED tearing remains open.

## Input timing

The normal menu calls `Menu::poll` on every foreground pass and samples keys from the idle panel writer during a transfer. Once Live takes over, it shares `run_native` with music playback. That loop scheduled the next GPIO sample 1,000 µs after the current poll. The `23ea4a5` change moved the GPIO snapshot ahead of the scheduled poll's audio work and kept the 1 ms interval. The `51756dd` fix discards a partial turn when playback exits and retains the last sampled phase. It addresses a direction change across the return to the menu.

If an intermediate quadrature phase starts and ends between two samples, the next read can show a two-bit transition. The decoder clears partial motion on that ambiguous transition. The [menu bench calibration](../history/menu.md#bench-calibration) found two edges per detent on the tested Nano. The [polling budget sweep](../firmware/controls.md#polling-budget-under-load) already showed that 1 ms polling lost steps with synthetic 800 µs edge spacing, while 400 µs polling captured the tested sequence at every offset.

Native playback now uses the same 400 µs polling target as the board controls model. Audio service still surrounds the scheduled control work, and the UI still advances in whole elapsed milliseconds. GPIO phase mapping, detent count, debounce and panel transfers retain their existing code. The target is a foreground schedule, so SD, codec, USB or other work can extend the actual interval.

## Reproduction and checks

Build the baseline firmware with `./scripts/player.sh build` before applying the firmware change and save the ELF from `./scripts/player.sh path` with `cp "$(./scripts/player.sh path)" target/060-detents-baseline.elf`. Use the new simulator test with that baseline image, then rebuild the firmware and rerun against the updated ELF.

```sh
NANO_RX="$PWD/target/060-detents-baseline.elf" cargo test --offline --locked --release \
  -p opendac-sim --test lifecycle live_tools::linked_gpio_detents_in_menu_and_live_sine -- --ignored --exact

./scripts/player.sh build
elf=$(./scripts/player.sh path)
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test lifecycle live_tools:: -- --ignored

NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim --test dual_core \
  linked_player_profile_reports_live_and_retired_metrics -- --ignored --exact

cargo test --offline --locked -p opendac-board --test wheel_power -- --nocapture
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf"
node scripts/audit-player-panics.mjs "$elf"
./scripts/check.sh
```

The replay drives GPIO levels independently of guest reads. It compares both directions in the idle tone editor and checks the PCM frequency after each live detent with USB power absent. It also checks the I²S frame cadence, signal during retuning and retirement after a simulated wheel hold. The usual linked Live tests send tuning commands through HID, which bypasses the physical decoder.

The idle editor accepted both directions on the baseline ELF from `79cf62d`. The live replay on the same ELF reached 540, 640 and 540 Hz, then stayed at 540 Hz when the fourth detent should have returned it to 440 Hz. The 400 µs build reached all four expected frequencies in order. All six linked Live tests and the linked 96 kHz playback profile test passed. The timing sweep and host suite passed as well. The linked memory check reported a 229,376-byte RX image, 5,652 bytes between low RX and the high page against a 4,096-byte minimum, and a 32-byte compile-time Scratch gap. The panic audit completed with eight direct application sites and three indirect calls in crash-path functions.

## Limits

The replay uses modeled GPIO, power and audio hardware. The 800 µs phase duration is a stress case drawn from the existing sweep. Actual phase spacing, contact bounce and worst-case capture gaps on the Nano remain unmeasured. A diagnostic run starting the first turn 2.5 ms earlier still lost its 800 µs intermediate phase on the updated ELF. A temporary simulator trace placed the first subsequent `Menu::pins` read about 1.95 ms after that phase began. The trace establishes a remaining capture gap in the modeled workload. It leaves the source of that gap and the physical timing unresolved. Physical wheel behavior, visible OLED output and analog continuity need a hardware follow-up.
