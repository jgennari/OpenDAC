# Stock player and USB Live on the Echo Nano

The pinned 1.6.0 slot contains two stock USB personalities behind one USB controller. The observed mass-storage path tears down local playback before entering USB mode. A second path advertises 48 kHz stereo USB audio and Consumer Control HID. The existing EchoLab Live USB driver resets and configures the same controller. **Running the current Live driver alongside stock USB would create conflicting ownership.** A stock player with Live control remains an integration project.

## Reproduce offline

From the repository root, run the [read-only evidence CLI](../board/research/hybrid_usb.py) with local Capstone and the installed slot backup.

```sh
PYTHONPATH=target/ref target/board-venv/bin/python -B \
  board/research/hybrid_usb.py "$(cat target/usb/backup-path)/slot-0.bin"
```

The CLI requires an 11 MiB regular file with SHA-256
`20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`.
It verifies selected Thumb instructions, literal loads, callback and descriptor pointers, and reports descriptor fields and overlay intersections. It opens only the supplied backup as input, never executes firmware, and writes its report to stdout. Module locations below are module-relative offsets and RAM ranges have exclusive ends.

## USB paths in the pinned slot

| Path | Slot evidence |
| --- | --- |
| Cable detection and player teardown | M0+199ba calls M0+5590, which extracts USB B-valid from bit 1 at `0x500100e8`. The stock transition clears the audio initialization byte at M0+19ae8, walks the exit callbacks at +19aee and requests both GPIO1.4 and GPIO2.2 low at +19b0c and +19b2a. The M33 exit callback at +2f80 can shut down the codec and stop the stream first. The later branch at M0+19ba2 dispatches selector 11. The earlier bench trace observed M33 dropping GPIO2.2 before the resident GPIO1.4 call during player-to-storage transition. [USB latch capture](usb-capture.md#observed-player-to-usb-transition) |
| Overlay and mode setup | M9+278 calls the overlay loader for M10 with flags 7. M10+62 reads the settings byte at `0x0300d164 + 0x247`. Value 0 selects mask 1 and value 1 selects mask 4. M10+96 loads M12 on the storage branch and +ba loads M11 on the audio branch. The corresponding initializers are M12+86 and M11+3c8, as read from M10's mode records at `0x0300e6d4` and `0x0300e6e4`. Both modes register a descriptor and callback record through M10+978. |
| Mass storage | M12 advertises `071b:3203`, one `08/06/50` interface and bulk endpoints `0x81` and `0x01`. Its configuration variants advertise 64- and 512-byte bulk packets. The owner previously mounted both storage volumes with this identity. [Stock storage observation](recovery.md#bench-observation-on-the-owners-unit) |
| USB audio | M11 advertises `071b:3209`. The configuration at `0x0300e98c` contains AudioControl, AudioStreaming with a zero-bandwidth alternate setting, and an active alternate setting with two 16-bit channels at 48 kHz. Isochronous OUT endpoint `0x02` advertises a 192-byte packet. Interface 2 has interrupt endpoints `0x83` and `0x03`. The report descriptor declares Consumer Control input. M11+6ea and +71e call the same codec and I²S setup as M33+23dc and +23f2. The descriptor and code establish a host-to-device USB audio path in the slot. This investigation did not verify the setting in the stock UI, enumeration, host playback or simultaneous local playback. |

## Ownership and feasibility

M10's IRQ handler reads the controller at `0x60080000`. M10+906 installs vector entry 21 through the resident VTOR helper, and +1f0 restores the default handler on exit. M10 serves configuration descriptors and delegates requests through the active class record. [Live USB](../board/src/bin/menu/usb.rs) independently masks interrupt delivery, disconnects, soft-resets that controller, programs FIFOs and polls the device state. [Live's control endpoint](../board/src/bin/menu/usb/control.rs) has one vendor-defined HID interface and handles 64-byte Feature reports. The [host matcher](../sim/src/live/worker.rs) expects Live's `1209:0001` identity and `ff31:01` usage. Stock's Consumer Control input cannot serve the existing Live client.

The overlap check gives concrete limits on transplanting overlays. M10 overlays M1, M21 and M22 code starting at `0x030793e8` and reuses their data at `0x0300e6bc`. The resident overlay loader copies code and data and zeroes BSS according to its flags. M12's BSS also intersects M33's initialized data in `[0x03022fc8, 0x03031488)`. Keeping the unmodified storage and player modules active would therefore require resolving buffer overlap in addition to bypassing the teardown. M11 and M33 have no descriptor-declared range intersection with each other, but both initialize the same codec and I²S bus and share the byte at `0x0300d0cc`. Overlay descriptors alone do not establish which other regions, timers or callbacks are live.

- **Local stock player plus Live control.** A candidate would need one owner for USB and EP0. Extending the stock stack with a vendor-defined HID function is one option. Even a HID-only player mode needs a verified overlay lifetime, a reachable attach path that preserves playback, enough endpoint/FIFO capacity and a host contract for the new interface. A composite storage/HID device would still face stock's playback teardown and storage/player RAM overlap. The prior product-string probe demonstrates descriptor delivery in stock storage mode and gives no evidence of a HID Feature exchange. [Product-string probe](usb-capture.md)
- **Stock USB audio as an alternative.** M11 is the strongest evidence for delivering host PCM while retaining the stock audio pipeline. It advertises a dedicated audio mode, with no mass-storage interface in its configuration. It does not expose Live commands, screen mirroring or stock local-file playback over USB. Adding Live to this mode would require one stack to route both audio and HID requests, with verified endpoint/FIFO allocation and service timing while isochronous traffic runs.

Neither option has an established RAM allocation, safe mode-switch sequence, or acceptable USB service latency alongside stock audio, storage and UI work. Switching personalities also changes the host's interface set. Re-enumeration, safe unmount before leaving storage, and returning to stock local playback are separate validation cases.

## Recovery boundary

M9+4ac–4ca and M21+2f8–316 contain the stock ROM-remap and VTOR-clear sequence, then the conditional `0xffff18af` write to `0x5002004c` and `0x05fa0007` write to AIRCR. The CLI verifies those instructions and constants in the application slot. The earlier analysis traced the request through a separately pinned NandBoot2 fixture, and the bench recovered through physical Loader entry with a usable transport. Those results do not identify the owner's installed loader or guarantee Loader entry after an early crash. The preserved secondary stock slot is a backup, with no demonstrated automatic fallback once a valid application takes control. Keep this investigation offline. The CLI produces no firmware candidate and provides no installation path. [Software Loader evidence](usb-loader-return.md) · [Physical recovery and backup record](recovery.md#recovery-after-the-interactive-menu)
