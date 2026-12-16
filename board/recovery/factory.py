"""Read-only check of the two original application backups and optional retail IMG."""
import argparse
from hashlib import sha256
from pathlib import Path
import struct

import stock

SLOT_SIZE = stock.IMAGE_SIZE - 4
FACTORY = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"


def check_slots(folder: Path) -> bytes:
    for sector in (0, 26624):
        path = folder / f"slot-{sector}.bin"
        if not path.is_file() or path.stat().st_size != SLOT_SIZE:
            raise ValueError(f"{path.name} missing or incorrect length")
        data = path.read_bytes()
        if sha256(data).hexdigest() != FACTORY:
            raise ValueError(f"{path.name} differs from the original bench capture")
    return data


def compare(factory: bytes, retail: bytes) -> None:
    release, _ = stock.identify(retail)
    if release.version != "1.6.0":
        raise ValueError("expected retail 1.6.0")
    base, = struct.unpack_from("<I", factory, stock.HEADER)
    module = stock.HEADER + 8 + 27 * stock.ENTRY.size
    load, _, size, *_ = stock.ENTRY.unpack_from(factory, module)
    start = stock.HEADER + load - base
    end = start + size
    # Compare every byte outside the two date fields and module 27 as well.
    expected = bytearray(retail[:-4])
    for offset in (2, release.header_copy + 2):
        expected[offset] = 3
    expected[start:end] = factory[start:end]
    if factory != expected:
        raise ValueError("unexpected differences outside module 27 and header dates")
    count = sum(a != b for a, b in zip(factory[start:end], retail[start:end]))
    print(f"Retail comparison: two date bytes and {count} bytes inside module 27 differ")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--retail", type=Path)
    args = parser.parse_args()
    try:
        data = check_slots(args.folder)
        print(f"Both 11 MiB application backups match {FACTORY}")
        if args.retail:
            compare(data, args.retail.read_bytes())
    except (OSError, ValueError) as exc:
        parser.exit(1, f"Rejected: {exc}\n")
