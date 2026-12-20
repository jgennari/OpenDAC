# Phase 5 Live verification

> The first Phase 5 evidence used the retired 64 KiB menu. The offline checker now accepts the linked Virtual Nano player. [Active builds](build-map.md)

The host checker drives Music from Home through the Live HID feature reports and verifies the resulting OLED mirror. It starts from an awake Home with Music highlighted. The default device scenario exercises the empty slot using Select, Rotate and Back. The card scenario opens Folders, checks the first two WAV rows, and finds the first track through Artists → Albums → Tracks. Both scenarios return to Home without starting playback.

## Reproduce offline

Use Python 3.10 or later. The tests use the standard library, an in-memory Live replay and an optional native Rust renderer. They exercise stale replies without resending input, sequence wrap, torn mirrors, invalid reports, wrong initial screens, fixture content and the three scenario sequences.

```sh
python3 -B scripts/phase5_test.py -v

phase5_work=$(mktemp -d)
cargo build --offline --locked -p echolab-board --bin menu --features live-player \
    --target-dir "$phase5_work"
python3 -B scripts/phase5_test.py --native-menu "$phase5_work/debug/menu" -v
cargo test --offline --locked -p echolab-board --test fat_phase5 --target-dir "$phase5_work"
```

The native renderer check compares actual Home and no-card Music frames. The card and playback scenarios use scripted replies offline. The Rust FAT tests separately exercise fragmented libraries, first PCM reads and the resumable reader.

To exercise this checker against the linked Thumb program, use the existing Unicorn and pyelftools environment and the 152 KiB Virtual Nano replay:

```sh
CARGO_TARGET_DIR="$phase5_work" ECHOLAB_REFRESH_SIM=0 ./scripts/live-size.sh --player
target/board-venv/bin/python -B scripts/phase5_test.py \
    --native-menu "$phase5_work/debug/menu" \
    --arm-menu "$phase5_work/thumbv7m-none-eabi/release/menu" -v
```

The Thumb test uses modeled EP0 for the no-card scenario and checks that navigation stays silent. Its wall-clock time is emulator time.

## Bench commands

These commands are for a later bench run. Use a Python environment with `hidapi` (the `hid` module). The checker requires a single interface reporting VID/PID `1209:0001`, usage page/usage `ff31:01`, manufacturer `EchoLab` and product `EchoLab Live`. Switch the desktop app to Simulator and leave the Nano controls alone during each run. The OLED can be absent. Its health bit is recorded in the diagnostic flags.

```sh
python3 -B scripts/phase5_verify.py device --scenario no-card --rounds 3
python3 -B scripts/phase5_verify.py fixture /tmp/echolab-phase5-wavs
python3 -B scripts/phase5_verify.py device --scenario card --rounds 3
```

For the card scenario, copy `SILENCE1.WAV` and `SILENCE2.WAV` to the root of a dedicated FAT32 test card and start with Folders selected. The fixture command creates files only in a new directory. Each file has 20 seconds of zero-valued 48 kHz stereo PCM16 and RIFF INFO title, artist, album and track number. Run one round from a cold boot, then repeat to measure revisits. Keep the cold and warm JSON results separately. Additional libraries need their own expected visible rows.

Playback is optional. Use only the generated fixture card with the output jack empty.

```sh
python3 -B scripts/phase5_verify.py device --scenario playback \
    --confirm-silent-fixture-and-empty-jack
```

Playback additionally requires a successful startup audio capability flag and DAC ID `43 13 10`. It checks Now Playing, Pause, Resume, Next and the return to the browser after Stop. If a playback step fails before Stop, the checker attempts one Back over the same HID session. A dropped or wedged connection can prevent that input from reaching the firmware. Keep the jack disconnected and verify idle state before restarting a failed playback run. The host confirmation is an operator attestation about the card contents and jack. Live cannot verify either condition.

## Timing and wire API

- Requests are 64-byte version-1 feature reports with a little-endian sequence. The checker uses Status `01/81`, Input `02/82`, Page `03/83` and Diagnostics `04/84`. It checks padding, reads all 16 framebuffer chunks from one revision and verifies the final status. A stale reply triggers another GET. Every input is sent once. [Live protocol](../src/live.rs), [diagnostics](../src/live/diagnostic.rs)
- `ack_ms` measures host time from sending input through its reply. `mirror_ms` measures through the first coherent expected framebuffer. It includes USB transfers, polling and mirror collection. `frame_crc32` identifies the captured pixels. Deploy health reports use FNV-1a instead.
- The 1,000 ms budget covers entering Music, finding the first selectable WAV after the card-ready screen and waiting for listed metadata rows. The 100 ms budget covers navigation and playback control feedback. Both are host-observed budgets. `--enforce-budgets` makes overruns fail after the scenario completes. The default reports overruns, with a five-second per-step deadline. The deadline applies between HID calls and cannot interrupt a stalled system call. [Roadmap targets](../ROADMAP.md#5-integrate-music-into-home--offline-components-available)
- A Now Playing frame can precede the first PCM write. A returned browser can precede output teardown. Live v1 exposes no Music first-PCM timestamp, completed Stop, scan completion, underrun count or stack watermark. Those measurements require firmware counters or independent bench capture. Physical OLED validation, automatic advance, corrupt-input recovery and removal/reinsertion remain bench gates. [Phase 5 gates](phase5.md#remaining-gates)

## Deploy and runtime gates

The original hardware run used the 64 KiB `live-menu` Loader profile, a 4 KiB proof page, the 16 KiB scratch window and a separate 4 KiB stack. Re-measure linked placement, worst-case stack, SD read latency, refill latency and USB service with Music active. Previous Bench proof results cover that workload. The candidate needs bounded read-only SD and a 48 kHz stereo PCM16 output path, with a usable Stop and software Loader return during faults. [Image proof](firmware-size.md#64-kib-hardware-trial), [player budget](player-budget.md), [SD host contract](sd.md)

The installer expects the verified primary preimage, unchanged stock secondary, same USB port through re-enumeration, full readback and return to Live. The historical startup check expected the no-card Home FNV-1a checksum `c491b213`, which matched the native and Thumb replay. A mount that changes the startup subtitle can change this checksum. Preserve `target/usb`, the original stock slot backups, and the known-good ELF and candidate. Software Loader return depends on responsive firmware. [Deploy procedure](deploy.md), [early boot recovery](recovery.md)
