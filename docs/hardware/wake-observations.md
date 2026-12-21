# Nano wake and muted Class H readback

HW 1.0.0 on USB, 2026-12-17. The installed primary at the end of this experiment was **live-stage**. Both variants kept GPIO1.4 low while claimed, both PCM channels manually muted during playback and PDN_HP asserted. Neither variant tests an analog waveform. The muted startup self-test is unchanged.

## Observations

Each explicit Start checked the bus, pin ownership and low pad levels, then issued one address-only probe at seven-bit address `0x33`. With both GPIOs low the address was NACKed. After raising only GPIO2.2 and waiting 4096 delay blocks, the device answered. Before writing new register data the five bytes were always the same, including on the next Start after staging.

| Register | Wake | Previously written during test |
| --- | --- | --- |
| Power `020000` | FE | FE at normal cleanup |
| PCM control `090003` | A8 | AB |
| Class H `0B0000` | 1E | 1F on stage |
| Headphone `080000` | 30 | 10 on stage |
| Slot B `05000B` | 0E | 0F |

The loss of programmed state across cycles favors reset or power cycling over a translator gate alone. This comparison still changes elapsed time along with GPIO2.2 and cannot distinguish the RESET ball from a switched supply. It establishes no voltage, impedance or independent jack isolation. The offline recording backend now uses the observed wake values. [Board evidence](board-evidence.md) · [Stock power-off analysis](analog-controls.md)

On explicit muted Start, **live-stage** checks FE/AB/1E/30 after identification and mute setup. It writes and verifies Class H 1F, waits 2048 delay blocks, rechecks FE/AB/1F, writes and verifies low-gain HP 10 and rechecks FE/AB before the normal receiver sequence. At 256 NOPs per block and an assumed 48 MHz, the two waits contain at least 21.84 and 10.92 ms of instructions respectively. Neither was calibrated on the pins. Cleanup lowers GPIO2.2 and releases the pins without an explicit mode clear. The next wake readback is the evidence for loss of state.

## Runs

| Primary | RX bytes | First Live health (ms) | Stop → fade end (frames) | Timed frames |
| --- | ---: | ---: | ---: | ---: |
| live-observe | 29008 | 1412 | 7650 → 8130 | 144000 |
| live-stage | 29244 | 1531 | 7282 → 7762 | 144000 |
| live-stage repeat without flashing | same | — | 7282 → 7762 | 144000 |

Each install returned through Loader with primary readback verified and the stock secondary unchanged. Live reported DAC ID `43 13 10`, framebuffer checksum `29c66f8a` and clear flags. The timed runs reported error 0 and four zero status bytes. In ARM emulation a Class H mismatch aborted before TX with wake cleanup. The stage stack watermark was 3160/4096 bytes. The verified stage ELF matched the deployed ELF byte for byte.

- Observe SHA-256 `dc13cb93c1d19e8ed78ee5a1be9b9e61b60bc1cf7a81f72d8f28c7fb98d07f99`
- Stage SHA-256 `d75203733c1fd9cfadeedc167b9579d5c8f42d12bb0179fb1993b5116d9611f6`
- Secondary SHA-256 `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`

Local artifacts are in `target/deploy/slots-5ij85bqj` and `target/deploy/slots-koefh3an` respectively. The repeat log is `target/obj3-repeat.log`.

## Historical bench commands

The retired installer used `./scripts/deploy.sh check-observe` or `check-stage` for offline checks. On the [muted bench](../history/pinned-deploy.md), `install-observe` and `install-stage` changed the primary and exercised early stop and timed completion. With either installed, `./scripts/deploy.sh test-observe` repeated both without flashing and recorded each snapshot for comparison. `target/debug/echolab-sim --live-wake` alone reads the cached pre-write snapshot from the most recent successful Start (op 07). It does not wake the DAC or report its current state.
