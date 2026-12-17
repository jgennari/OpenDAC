# Echo Nano 1.6.0 trace retrieval

Use a spare microSD to hold a buffered trace from an instrumented copy of stock 1.6.0. Read the card externally, or copy the completed file over stock USB mass storage. The installed code establishes both storage paths. The paths inspected did not establish a trace exporter in unmodified stock.

| Transport | Local stock evidence and limits |
| --- | --- |
| **microSD** | The device record at file offset `0x249dc` selects device class 4 and gives M0+13158 as its write callback. M0+1b83e dispatches via record +8. Startup installs M0+13088 at card state +0x24. That routine passes 512-byte blocks and descriptors `0x2758`/ `0x2759` (CMD24/CMD25) to M0+11aa8. The removable card uses controller 0. This establishes stock sector writes with initialized card state. [Stock card setup](sd.md#stock-160-evidence) |
| **Normal USB** | M12's configuration at file offset `0x566c4` specifies SCSI bulk-only mass storage (`08/06/50`). Its READ(10) case (+022c) reaches M0+1b7f6 at +0db2 and sends the storage buffer on bulk IN at +0e6e. The owner previously mounted both the internal and card volumes as `071b:3203`. Save the trace before switching modes. The USB-related transition at M0+19aee runs overlay teardown, then +19b0c and +19b2a drive GPIO1.4 and GPIO2.2 low. [USB observation](recovery.md#bench-observation-on-the-owners-unit) · [Teardown](stock-rails.md#overlay-entry-and-exit) |
| **Rockchip USB Loader** | Bench readback through `2207:262d` verified persistent application LBAs after a reset into Loader. The recorded test establishes sector readback. RAM trace retention and retrieval across that reset remain unverified. [Loader readback](recovery.md#bench-observation-on-the-owners-unit) |

## First capture

1. Keep a bounded RAM buffer in memory reserved across the traced overlays. Record ordered call IDs, timer ticks, GPIO commands, and I²C results at the transfer layer. The stock codec read wrapper can return stale data after a bus failure. Firmware records establish software order and status. Physical rail voltage, RESET timing and bus waveforms require independent measurements. [Codec transfer limits](audio-bus.md) · [Rail evidence](stock-rails.md)
2. Start with a known one-sector test record on a spare FAT32 card. Preallocate a fixed-size file on the host and independently verify its data-sector mapping and card identity. Write only the verified file data sector after capture, with stock card initialization complete and exclusive storage access. Check write completion and read back the sector before removal or USB handoff. Verify the record length and checksum on the host. This first test avoids filesystem metadata writes and internal flash writes.
3. Keep the verified stock backups and recovery path available before running an instrumented image. A fault before the card flush can lose the RAM trace. Sector writes, timing overhead and end-to-end retrieval from the instrumented build remain untested on hardware.

## Offline verification

The check reads the saved 1.6.0 slot through the existing SHA-256 guard and disassembles the relevant Thumb spans. Offsets in the table are hexadecimal.

```sh
PYTHONPATH=target/ref:board/research target/board-venv/bin/python -B - \
  "$(cat target/usb/backup-path)/slot-0.bin" <<'PY'
from pathlib import Path
import sys
from stock_rails import disassemble, read_slot, word

slot = read_slot(Path(sys.argv[1]))
assert word(slot, 0x249dc + 8) == 0x03063159
assert word(slot, 0x249dc + 0x24) & 0xffff == 4
assert slot[0x566cd:0x566d6] == bytes.fromhex("09 04 00 00 02 08 06 50 00")
assert slot[0x567a4:0x567a8] == bytes.fromhex("1b 07 03 32")
for span in """
0:1b83e:1b886 0:12178:12182 0:13158:131a6 0:130a2:130e4 0:11b86:11ba0
12:022c:0238 12:0d4e:0d58 12:0daa:0dbe 12:0e50:0e72 0:19ae6:19b2e
""".split():
    disassemble(slot, span)
PY
```
