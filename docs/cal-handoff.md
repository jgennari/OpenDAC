# Read-only Core B handoff

The `live-dma64` diagnostic captures the CAL (Core B) handoff once on Core A, after EchoLab installs its vector table and masks interrupts, before menu setup or the RX64 proof. It uses `core_start::capture_hardware()` for guarded CRU, PMU and GRF reads and reports the result of `Handoff::validate()`. The capture leaves the CAL gate, reset, PMU state and RAM alone. USB queries return the saved observation. Capture implementation (historical source: `../board/src/bin/menu/handoff.rs`) · [Register evidence and startup prerequisites](core-qualification.md) · [Earlier DMA handoff](dma-audit.md#usb-loader-handoff)

## Wire format

Live request `0x14` carries one page byte at offset 4 with zeros in bytes 5–63. Reply `0x94` echoes the version and sequence, carries `CAL1` in bytes 4–7, a page index as a little-endian u32 in bytes 8–11, then 13 little-endian u32 words. The diagnostic still accepts DMA requests at opcode `0x10` with their existing layouts.

| Page | Words in order |
| --- | --- |
| 0 | APLL CON0–2, MODE, CLKSEL0, CLKGATE0/3/4/5/6/7/8/9 |
| 1 | SOFTRST1/2/3, presence flags, validation code, PMU power-down request and status, GRF CPU ID and CAL status, four reserved zeros |

Presence bit 0 indicates both PMU words were read. Bit 1 indicates both GRF words were read. Absent groups carry zeros and decode to JSON `null`. Validation codes 0–6 map to eligible, PMU or GRF inaccessible, wrong core, CAL already released, high domain off, memory path gated or reset, and unrecognized clock profile. Code 7 is reserved for the shared validator's invalid-image refusal, which the register-only validation cannot produce. A refusal is a successful capture with raw evidence. An eligible capture only establishes that the saved register values meet the preflight checks.

## Offline verification

From the repository root, using the existing board Python environment with Unicorn and pyelftools:

```sh
export CARGO_TARGET_DIR=target/exp-cal-handoff
export CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=true
cargo build --offline --locked --release -p echolab-board --bin menu --features live-dma64
cargo build --offline --locked --release -p echolab-board --bin menu --features live-dma64 --target thumbv7m-none-eabi
elf="$CARGO_TARGET_DIR/thumbv7m-none-eabi/release/menu"
target/board-venv/bin/python -B board/hello/live_dma_verify.py "$elf" "$CARGO_TARGET_DIR/release/menu"
python3 -B -m unittest discover -s scripts -p test_cal_handoff.py
cargo test --offline --locked -p echolab-board --lib core_start::
for raw in target/ref/NANO_*.img.raw; do
  target/board-venv/bin/python -B board/image/loader_check.py "$raw" "$elf" --profile menu64
done
```

The 65,536-byte diagnostic RX image passed both saved Loader image checks. Fifteen linked Cortex-M3 replay scenarios passed with the original 4 KiB stack. The replay checks ordered, guarded MMIO reads, independently unavailable PMU and GRF paths, all validation outcomes reachable through the snapshot, malformed requests and immutability across menu activity. It also exercises the legacy DMA pages, RX64 proof, menu and Loader return. Five host tests and seven Core B model tests passed. The existing `live-player` release build separately passed its 152 KiB memory verification.

Local offline proof is in `target/exp-cal-handoff/proof/`. The saved `synthetic-capture.json` comes from querying the linked ELF in Unicorn with an eligible register fixture. `unicorn.log` records all replay scenarios and `player-build.log` records the player layout check. [Firmware replay](../board/hello/live_dma_verify.py) · [Host tests](../scripts/test_cal_handoff.py)

## Collecting the first hardware evidence

For an already running diagnostic image, use a Python environment containing `hidapi`. Record each boot separately. The handoff label records the operator's observation of how the device booted.

```sh
python3 scripts/cal_handoff.py --device usb-loader-reset > cal-usb.json
python3 scripts/cal_handoff.py --device battery-cold-boot > cal-battery.json
```

Each JSON file contains the two full replies as hex and the decoded fields. Replay a saved capture without USB access.

```sh
python3 scripts/cal_handoff.py --replay cal-usb.json
python3 scripts/cal_handoff.py --replay target/exp-cal-handoff/proof/synthetic-capture.json
```

## USB Loader result on HW 1.0.0

Two reads after the same Loader reset matched the [saved hardware capture](../board/tests/fixtures/cal-usb-loader.json). Replay it with `python3 -B scripts/cal_handoff.py --replay board/tests/fixtures/cal-usb-loader.json`. The register check returned `eligible`. Both PMU words were zero, the high memory domain reported power on, CAL reset was asserted (`SOFTRST3 = 4`) and CAL HCLK was ungated. All sampled gate registers were zero. CPU ID and CAL status were zero. The APLL words were `4020 9501 0001` in hex with MODE 1 and CLKSEL0 `0330`. DMAC1 was disabled with no active channel or pending event.

This capture left Core B in reset. It establishes the USB boot register state only. A battery cold boot is still pending. A later non-audio launch trial needs exclusive HIGHRAM0 and SYSRAM0 reservations, bounded and coherent cross-core SRAM access, and verified reset restoration. Mailbox publication and timing still need hardware qualification before integrating the worker with native clocks and DMA. The local FLAC originals are stereo 24-bit at 88,200 and 96,000 Hz. Their metadata was checked offline. Hardware playback qualification with those recordings remains pending. [Probe integration API](core-qualification.md#standalone-integration) · [Existing high-rate input results](large-card.md)
