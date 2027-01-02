# SDMMC1 executable overlay test

Run `./scripts/slot-overlay.sh [path/to/player.bin]` from the repository root.
The default is the standard 11 MiB player in `target/dist/firmware`. Use Node 24,
the Rust Thumb target and llvm-tools-preview, and fetch locked dependencies
first. The [standalone test](../overlay/README.md) runs first. CI uses the
same binary from the player ZIP. The driver configuration is local to this
experiment. Never install the test kernel or a modified slot.

The [packer](pack.mjs) reads a canonical base and makes separate records
under `target/overlay-proof`. The [test](../../sim/src/nano/slot_overlay.rs)
validates the original player, then constructs a disposable card in memory
with records at primary-relative sectors 2048, 2057 and 2066, beyond the
mirror. Each has room for the 24-byte OVR1 descriptor and 4096 payload
bytes. The test boots its own resident [kernel](kernel.rs) directly. It
does not boot the regular player or change its canonical zero padding rule.

The kernel uses the board driver with a single SDMMC1 owner. After FAT
identification it checks a pinned header at physical sector 8192. Each call
checks the complete record descriptor against a resident copy, reads via
CMD17, checks the destination CRC, synchronizes instruction fetch and
calls a fixed Thumb entry. It erases the window before the first load and
after each return or load error, then checks controller retirement.
The header and CRC catch mistakes. This assumes a trusted input pair.
There is no sandbox or code authentication.

A and B use the [PCM ABI](../overlay/README.md). The third module uses
the same call shape with a frequency and digest seed. It runs the actual
OpenDAC oscillator for 48 samples at 1 kHz. The host computes an independent
reference with the same library. There is no audio output. The test checks
A/B/tone/A, damaged header, ABI, second module and second sector of tone,
zeroed window, and at least 256 bytes of MSP margin on each path.
A missing result fails after five million modeled instructions.

The first local run produced 16, 24 and 1,898 bytes of code and constants
respectively. The standalone kernel occupied 10,484 bytes including vectors
and the driver. Peak MSP was 1,160 bytes on success and 1,024 on rejection.
The 4 KiB execution window is larger than these modules combined. This proves
the mechanism and does not demonstrate a net memory saving. Its address
overlaps historical stock state. See [storage constraints](../../docs/development/110-storage.md)
before considering any physical experiment.

## Primary-sector qualification

The same command also links a separate read-only [probe](probe.rs).
Virtual Nano supplies the original 11 MiB image at sector 8192 on both a
byte-addressed internal SD and a block-addressed MMC. The probe opens the
ordinary controller and verifies the header. It reads nine fixed sectors
twice in opposite orders using the board CMD17 driver. Expectations are
compiled from the clean host image. They cover the table, both ends of RX
and the companion, padding, mirror and final slot sector. The host compares
the complete slot after the run. No probe path enters loaded code.

The result mailbox contains overall status, last sector, count of completed
comparisons and original read status. A transfer failure (3) followed by
failed release (7) prohibits reuse even if the next request would read a
different module. A short transfer can fail with successful retirement.
The negative cases cover an absent header, mutations in each subsequent
sample, CRC error, timeout and early completion. Modeled address translation
cannot confirm a physical mapping or a card latency budget.

## Signal Tools from SDMMC1

The command also runs [the independent module tests](../../scripts/signal-overlay.sh)
and links a [Signal Tools kernel](signals.rs). On another disposable card,
primary-relative LBAs 2048 and 2080 hold two SIG1 binaries in separate
16 KiB extents. Their expected lengths and CRCs come from the host build.
The guest has no embedded fallback renderer. The host verifies that the
original extents were empty. This is a fixture layout only.

Each request opens the controller, checks the slot header, copies the
requested sectors through one 512 B buffer, checks the destination and ABI,
then retires storage before executing either entry point. The kernel calls
init and render for 440 Hz sine, linear sweep and 440 Hz sine in succession.
Each module returns before the next request. Code and state are cleared
together even after partial reads. Failed retirement ends the run.

The host compares all stereo words of each 480-frame block with Live and
counts resident service callbacks. It checks final erasure and exercises
absent or corrupt B, interrupted transfers and failed retirement. Mailbox
words 0–4 hold status, three render counts and the underlying load error.
Word 8 counts service calls. Test-only buffers start at 0x03010000 for output
and 0x03020000 for opaque state. These addresses would collide with player
data. Only the candidate execution range 0x03018000–0x0301bfff is under
consideration for the player. No DMA, IRQ or concurrent storage use occurs
in this kernel. See the [migration plan](../../docs/development/120-dynamic.md).
