# Phase 5 Live verification

> The first Phase 5 evidence used the retired 64 KiB menu. [Active builds](../build-map.md)

> **Historical verification, removed in v0.3.0.** The Phase 5 Python checker and live bench scripts were retired with the Python tooling. The measurements, protocol notes and gate descriptions below remain as evidence. Current linked Virtual Nano tests live in [sim/tests/nano_endurance.rs](../../sim/tests/nano_endurance.rs) and [sim/tests/nano.rs](../../sim/tests/nano.rs).

The host checker drives Music from Home through the Live HID feature reports and verifies the resulting OLED mirror. It starts from an awake Home with Music highlighted. The default device scenario exercises the empty slot using Select, Rotate and Back. The card scenario opens Folders, checks the first two WAV rows, and finds the first track through Artists → Albums → Tracks. Both scenarios return to Home without starting playback.

## Historical reproduce and bench commands

**Removed in v0.3.0.** The Python Phase 5 host checker, native-menu comparison, live HID checker and fixture generator are no longer in the tree. The historical checker used an in-memory Live replay, an optional native Rust renderer, a Python HID environment requiring VID/PID `1209:0001`, usage page/usage `ff31:01`, manufacturer `EchoLab` and product `EchoLab Live`, and scripted no-card, card and playback scenarios. Current offline coverage uses the Rust simulator tests linked above; physical bench checks use the native emulator CLI documented in [sim/README.md](../../sim/README.md).

The former checker required a single Live interface, took cold and warm JSON results separately, and kept the output jack empty for the optional playback scenario. The scenario contract remains useful evidence: empty-card navigation; card rows; Artists → Albums → Tracks navigation; Now Playing, Pause, Resume, Next and stop; startup audio flag and DAC ID `43 13 10`; and one fallback Back attempt when a playback step failed.

## Timing and wire API

- Requests are 64-byte version-1 feature reports with a little-endian sequence. The checker uses Status `01/81`, Input `02/82`, Page `03/83` and Diagnostics `04/84`. It checks padding, reads all 16 framebuffer chunks from one revision and verifies the final status. A stale reply triggers another GET. Every input is sent once. [Live protocol](../../src/device_protocol.rs), [diagnostics](../../src/device_protocol/diagnostic.rs)
- `ack_ms` measures host time from sending input through its reply. `mirror_ms` measures through the first coherent expected framebuffer. It includes USB transfers, polling and mirror collection. `frame_crc32` identifies the captured pixels. Deploy health reports use FNV-1a instead.
- The 1,000 ms budget covers entering Music, finding the first selectable WAV after the card-ready screen and waiting for listed metadata rows. The 100 ms budget covers navigation and playback control feedback. Both are host-observed budgets. `--enforce-budgets` makes overruns fail after the scenario completes. The default reports overruns, with a five-second per-step deadline. The deadline applies between HID calls and cannot interrupt a stalled system call. [Roadmap targets](../../ROADMAP.md#library-and-controls)
- A Now Playing frame can precede the first PCM write. A returned browser can precede output teardown. Live v1 exposes no Music first-PCM timestamp, completed Stop, scan completion, underrun count or stack watermark. Those measurements require firmware counters or independent bench capture. Physical OLED validation, automatic advance, corrupt-input recovery and removal/reinsertion remain bench gates. [Phase 5 gates](phase5.md#remaining-gates)

## Deploy and runtime gates

The original hardware run used the 64 KiB `live-menu` Loader profile, a 4 KiB proof page, the 16 KiB scratch window and a separate 4 KiB stack. Re-measure linked placement, worst-case stack, SD read latency, refill latency and USB service with Music active. Previous Bench proof results cover that workload. The candidate needs bounded read-only SD and a 48 kHz stereo PCM16 output path, with a usable Stop and software Loader return during faults. [Image proof](../firmware/firmware-size.md#64-kib-hardware-trial), [player budget](player-budget.md), [SD host contract](../firmware/sd.md)

The installer expects the verified primary preimage, unchanged stock secondary, same USB port through re-enumeration, full readback and return to Live. The historical startup check expected the no-card Home FNV-1a checksum `c491b213`, which matched the native and Thumb replay. A mount that changes the startup subtitle can change this checksum. Preserve `target/usb`, the original stock slot backups, and the known-good ELF and candidate. Software Loader return depends on responsive firmware. [Deploy procedure](pinned-deploy.md), [early boot recovery](../recovery.md)
