# Disconnected-pad native-rate DMA TX trial

Build the combined 64 KiB monitor with `live-dma-trial`. It accepts the existing read-only DMA1 and CAL1 commands, the separate CALB handshake and the finite TXD1 trial. When qualifying both on one boot, run CALB first. The transport trial rechecks that CAL is in reset and blocks after an unconfirmed CAL cleanup. Once a transport attempt starts, the monitor refuses further CAL launches for that boot.

TXD1 checks both I²S1 pinmux routes for disconnection and requires idle, clocked I²S1, a disabled and idle DMAC1, and masked DMA/I²S IRQs. The monitor never configures the DAC, HP amplifier or supply lines. The trial uses the inherited 48 MHz parent and leaves the PLL untouched. It switches only the stopped I²S1 route and TX format. Channel 5 sends two finite blocks via hardware request 2 to the I²S1 TX register. The first block contains 480 zero frames. The second contains 480 zero drain frames. The guards and source blocks occupy `[0x03005000, 0x03006e40)`, below handoff state at `0x03007000` and the CAL marker line at `0x03007fe0`. The monitor does not use this range for the CPU scratch sweep.

The firmware observes FIFO priming before starting TX, checks the channel's raw completion and disable together twice, and records peak FIFO occupancy, DMA errors, TX status and elapsed Core A cycles through FIFO empty. It checks the elapsed interval within 5% of the programmed rate, with a 20 ms service cap and separate bounded halt attempt. The timing test is relative to the inherited parent and includes observation latency. A pass also requires quiet final DMA and I²S state, both 32-byte guards and both source blocks unchanged, and readback of the original clock route and TX format. An unconfirmed halt leaves the route and buffers reserved. An unconfirmed halt or rollback blocks another trial and software Loader return for that boot.

## Running the combined monitor

The operator deploys the monitor through the existing verified Loader procedure. The host tool only uses Live HID with an already running image. It sends one Start command per requested rate, stops the sequence on a failed report, and never automatically resends Start.

```sh
python3 -B scripts/cal_probe.py --device > cal-probe.json
python3 -B scripts/dma_trial.py --device 88200 96000 > native-tx.json
python3 -B scripts/dma_trial.py --status
python3 -B scripts/dma_trial.py --replay native-tx.json
```

A TXD1 request carries Live version 1, opcode `0x16`, little-endian sequence, little-endian u32 rate at bytes 4–7 and zero padding. Rate 0 queries the cached result. Reply `0x96` echoes sequence, carries ASCII `TXD1` at bytes 4–7, then fourteen little-endian u32 words as defined by [the host decoder](../scripts/dma_trial.py).

## Offline checks

```sh
export CARGO_TARGET_DIR=target/launch/build-transport
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true
cargo build --offline --locked --release -p echolab-board --bin menu --features live-dma-trial --target thumbv7m-none-eabi
target/board-venv/bin/python -B board/hello/live_dma_trial_verify.py "$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
python3 -B -m unittest discover -s scripts -p test_dma_trial.py
```

## Qualification limits

The linked replay supplies a modeled clock, DMA request and FIFO. Bench results must come from the Nano running the exact combined image. A hardware pass shows bounded progress of the tested finite silent transaction and verified register rollback on the tested boot path. Zero source data and DMA completion alone cannot prove arbitrary-pattern SRAM visibility or sample order at the serializer. That needs a distinct memory visibility trial and electrical capture. Disconnected pads prevent independent measurement of sample rate, bit clock, jitter and channel alignment. The test leaves the codec and amplifier untouched, so it cannot establish their analog power or mute state or qualify listening. Battery cold boot, real 24-bit FLAC playback of the 88.2 and 96 kHz recordings, sustained DMA refill under SD and UI load, and the boosted APLL path remain separate hardware qualifications.
