"""Offline only. Replay larger one-module loads in memory, never emit an image."""
import argparse
from hashlib import shake_256
from io import BytesIO
from pathlib import Path

from elftools.elf.elffile import ELFFile

import loader_check
import nano
from nano import require


def probe(raw, elf):
    original = nano.elf_rx(elf, "menu")
    reset = nano.vectors(original, "menu")
    parts = {s.name: s["sh_size"] for s in ELFFile(BytesIO(elf)).iter_sections()
             if s["sh_flags"] & 2 and s["sh_size"]}
    print(f"Live RX {len(original)}, remaining {nano.MENU_LIMIT - len(original)}, "
          f"alignment {len(original) - sum(parts.values())}, sections {parts}")
    for size in (len(original), 32768, 32770, 49152, 65536, 98304, 131072, 157412):
        # Exercise partial sectors and make dropped or zero-filled pages visible.
        rx = original + shake_256(b"EchoLab size probe").digest(size - len(original))
        slot = bytearray(nano.pack(original, "menu"))
        end = (nano.CODE + size + 3) & ~3
        header, mirror = nano.header(end, "menu")
        slot[:nano.TABLE] = slot[mirror:mirror + nano.TABLE] = header
        slot[nano.CODE:nano.CODE + size] = rx
        # Update code length and empty data source, keeping the VTOR convention.
        nano.PAIR.pack_into(slot, nano.TABLE + 16, size, nano.BASE + end - nano.TABLE)
        require(nano.layout(slot, 1) == (rx, mirror), "incorrect synthetic slot")
        require(loader_check.replay(raw, bytes(slot), rx, reset) == nano.BASE,
                "loader selected unexpected vectors")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("elf", type=Path)
    args = parser.parse_args()
    probe(nano.read(args.raw, 18432), nano.read(args.elf, 32 << 20))
